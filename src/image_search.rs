// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Searching images for existing items across Open Food Facts and
//! Wikimedia.
//!
//! Results are handed to clients as opaque tokens. Thumbnails and imports go
//! through the server by token, so the browser never loads anything from a
//! third party and never tells the server which URL to fetch.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hol_core::ImageId;
use serde::Serialize;
use uuid::Uuid;

use crate::images::{self, ImageError, Images};
use crate::lookup::{self, Lookup};
use crate::wikimedia::{self, Kind, Wikimedia};

const TTL: Duration = Duration::from_mins(15);
const MAX_CACHED: usize = 500;
const MAX_QUERY: usize = 100;

#[derive(Clone)]
enum Candidate {
    Product(lookup::Hit),
    Wiki(wikimedia::Hit),
}

#[derive(Debug, Serialize)]
pub struct CandidateView {
    pub token: Uuid,
    pub title: String,
    pub subtitle: Option<String>,
    pub source: &'static str,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub candidates: Vec<CandidateView>,
    /// Some sources were skipped because of their rate limits.
    pub limited: bool,
}

#[derive(Debug, Serialize)]
pub struct Imported {
    pub id: ImageId,
    /// For product images: barcode and "brand · quantity".
    pub barcode: Option<String>,
    pub details: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("search text must have 1 to {MAX_QUERY} characters")]
    InvalidQuery,
    #[error("search result expired, search again")]
    UnknownToken,
    #[error("image source not reachable")]
    Upstream,
    #[error(transparent)]
    Image(#[from] ImageError),
}

#[derive(Clone)]
pub struct ImageSearch {
    lookup: Option<Lookup>,
    wiki: Option<Wikimedia>,
    cache: Arc<Mutex<HashMap<Uuid, (Instant, Candidate)>>>,
}

fn details(brand: Option<&str>, quantity: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = [brand, quantity].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

impl ImageSearch {
    #[must_use]
    pub fn new(lookup: Option<Lookup>, wiki: Option<Wikimedia>) -> Self {
        Self {
            lookup,
            wiki,
            cache: Arc::default(),
        }
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.lookup.is_some() || self.wiki.is_some()
    }

    fn remember(&self, candidate: Candidate) -> Uuid {
        let token = Uuid::new_v4();
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|_, (at, _)| at.elapsed() < TTL);
        if cache.len() >= MAX_CACHED
            && let Some(oldest) = cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| *k)
        {
            cache.remove(&oldest);
        }
        cache.insert(token, (Instant::now(), candidate));
        token
    }

    fn candidate(&self, token: Uuid) -> Result<Candidate, SearchError> {
        let cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .get(&token)
            .filter(|(at, _)| at.elapsed() < TTL)
            .map(|(_, c)| c.clone())
            .ok_or(SearchError::UnknownToken)
    }

    /// Searches all enabled sources. A failing source is skipped.
    pub async fn search(&self, query: &str, lang: &str) -> Result<SearchResult, SearchError> {
        let query = query.trim();
        let n = query.chars().count();
        if n == 0 || n > MAX_QUERY || query.chars().any(char::is_control) {
            return Err(SearchError::InvalidQuery);
        }
        let products = async {
            match &self.lookup {
                Some(l) => l.search(query, lang).await,
                None => Ok(Some(Vec::new())),
            }
        };
        let wiki = async {
            match &self.wiki {
                Some(w) => w.search(query, lang).await,
                None => Ok(Vec::new()),
            }
        };
        let (products, wiki) = tokio::join!(products, wiki);
        let (products, limited) = match products {
            Ok(Some(p)) => (p, false),
            Ok(None) => (Vec::new(), true),
            Err(e) => {
                tracing::warn!(error = %e, "product search failed");
                (Vec::new(), false)
            }
        };
        let wiki = wiki.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "wikimedia search failed");
            Vec::new()
        });

        // Encyclopedia lead images first, then products, then Commons files.
        let (lead, files): (Vec<_>, Vec<_>) =
            wiki.into_iter().partition(|h| h.kind == Kind::Wikipedia);
        let mut candidates = Vec::new();
        for hit in lead {
            candidates.push(CandidateView {
                title: hit.title.clone(),
                subtitle: None,
                source: "Wikipedia",
                token: self.remember(Candidate::Wiki(hit)),
            });
        }
        for hit in products {
            candidates.push(CandidateView {
                title: hit.name.clone(),
                subtitle: details(hit.brand.as_deref(), hit.quantity.as_deref()),
                source: "Open Food Facts",
                token: self.remember(Candidate::Product(hit)),
            });
        }
        for hit in files {
            candidates.push(CandidateView {
                title: hit.title.clone(),
                subtitle: None,
                source: "Wikimedia Commons",
                token: self.remember(Candidate::Wiki(hit)),
            });
        }
        Ok(SearchResult {
            candidates,
            limited,
        })
    }

    /// A small, re-encoded preview of a search result.
    pub async fn thumb(&self, token: Uuid) -> Result<Vec<u8>, SearchError> {
        let bytes: Option<Bytes> = match self.candidate(token)? {
            Candidate::Product(hit) => {
                let l = self.lookup.as_ref().ok_or(SearchError::Upstream)?;
                l.image(hit.thumb)
                    .await
                    .map_err(|_| SearchError::Upstream)?
            }
            Candidate::Wiki(hit) => {
                let w = self.wiki.as_ref().ok_or(SearchError::Upstream)?;
                w.thumb(&hit).await.map_err(|_| SearchError::Upstream)?
            }
        };
        let bytes = bytes.ok_or(SearchError::Upstream)?;
        tokio::task::spawn_blocking(move || images::process_to(&bytes, images::THUMB_DIM))
            .await
            .map_err(|_| SearchError::Upstream)?
            .map_err(SearchError::from)
    }

    /// Stores a search result as a new item image, with attribution.
    pub async fn import(
        &self,
        token: Uuid,
        lang: &str,
        images: &Images,
    ) -> Result<Imported, SearchError> {
        match self.candidate(token)? {
            Candidate::Product(hit) => {
                let l = self.lookup.as_ref().ok_or(SearchError::Upstream)?;
                let Ok(Some((_, Some(url)))) = l.product(&hit.barcode, lang).await else {
                    return Err(SearchError::Upstream);
                };
                let bytes = l
                    .image(url)
                    .await
                    .map_err(|_| SearchError::Upstream)?
                    .ok_or(SearchError::Upstream)?;
                let id = images
                    .store_with_source(bytes, Some(l.source(&hit.barcode)))
                    .await?;
                Ok(Imported {
                    id,
                    details: details(hit.brand.as_deref(), hit.quantity.as_deref()),
                    barcode: Some(hit.barcode),
                })
            }
            Candidate::Wiki(hit) => {
                let w = self.wiki.as_ref().ok_or(SearchError::Upstream)?;
                let (bytes, source) = w
                    .image(&hit)
                    .await
                    .map_err(|_| SearchError::Upstream)?
                    .ok_or(SearchError::Upstream)?;
                let id = images.store_with_source(bytes, Some(source)).await?;
                Ok(Imported {
                    id,
                    barcode: None,
                    details: None,
                })
            }
        }
    }
}
