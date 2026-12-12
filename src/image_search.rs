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

use crate::fetch::FetchError;
use crate::images::{self, ImageError, Images};
use crate::lookup::{self, Lookup, LookupError};
use crate::wikimedia::{self, Wikimedia};

const TTL: Duration = Duration::from_mins(15);
const MAX_CACHED: usize = 500;
const MAX_QUERY: usize = 100;

type WikiResult = Result<Vec<wikimedia::Hit>, FetchError>;

/// Which sources to search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sources {
    All,
    /// Open Food Facts.
    Products,
    /// Wikipedia and Wikimedia Commons.
    Wikimedia,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Rate limited, by us or by the source.
    Busy,
    Failed,
}

/// How one source fared in a search.
#[derive(Debug, Serialize)]
pub struct SourceStatus {
    pub source: &'static str,
    pub status: Status,
    pub hits: usize,
    /// Details for logs and `hol sources check`; not sent to clients.
    #[serde(skip)]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub candidates: Vec<CandidateView>,
    /// One entry per enabled source.
    pub sources: Vec<SourceStatus>,
}

fn status<T>(
    source: &'static str,
    result: Result<Option<Vec<T>>, String>,
    busy: bool,
) -> (Vec<T>, SourceStatus) {
    let (hits, status, error) = match result {
        Ok(Some(hits)) => (hits, Status::Ok, None),
        Ok(None) => (Vec::new(), Status::Busy, None),
        Err(e) if busy => (Vec::new(), Status::Busy, Some(e)),
        Err(e) => (Vec::new(), Status::Failed, Some(e)),
    };
    if let Some(e) = &error {
        tracing::warn!(source, error = %e, "image search source failed");
    }
    let s = SourceStatus {
        source,
        status,
        hits: hits.len(),
        error,
    };
    (hits, s)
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

    /// Wikipedia lead images and Commons files. Commons files are mostly
    /// described in English, so Commons is also searched with the English
    /// titles of the articles Wikipedia found.
    async fn search_wikimedia(&self, query: &str, lang: &str) -> Option<(WikiResult, WikiResult)> {
        let w = self.wiki.as_ref()?;
        let lead = w.search_wikipedia(query, lang).await;
        // The English title of the best article first: it usually finds the
        // most and best described files.
        let mut terms = Vec::new();
        if let Some(t) = lead.as_ref().ok().and_then(|r| r.english.first()) {
            terms.push(t.clone());
        }
        if !terms.iter().any(|t| t.eq_ignore_ascii_case(query)) {
            terms.push(query.to_owned());
        }
        let mut files: Result<Vec<wikimedia::Hit>, FetchError> = Ok(Vec::new());
        for term in terms.iter().take(2) {
            match w.search_commons(term).await {
                Ok(hits) => {
                    if let Ok(f) = &mut files {
                        for h in hits {
                            if !f.iter().any(|x| x.file == h.file) {
                                f.push(h);
                            }
                        }
                    }
                }
                Err(e) => {
                    files = Err(e);
                    break;
                }
            }
        }
        Some((lead.map(|r| r.hits), files))
    }

    /// Searches all enabled sources. A failing source is skipped.
    pub async fn search(&self, query: &str, lang: &str) -> Result<SearchResult, SearchError> {
        self.search_in(query, lang, Sources::All).await
    }

    /// Searches some of the enabled sources. Clients query product and
    /// encyclopedia sources separately, so a slow one does not hold back
    /// the other.
    pub async fn search_in(
        &self,
        query: &str,
        lang: &str,
        which: Sources,
    ) -> Result<SearchResult, SearchError> {
        let query = query.trim();
        let n = query.chars().count();
        if n == 0 || n > MAX_QUERY || query.chars().any(char::is_control) {
            return Err(SearchError::InvalidQuery);
        }
        let products = async {
            let l = self
                .lookup
                .as_ref()
                .filter(|_| which != Sources::Wikimedia)?;
            Some(match l.search(query, lang).await {
                Ok(hits) => (Ok(hits), false),
                Err(e) => {
                    let busy = matches!(e, LookupError::Fetch(FetchError::RateLimited(_)));
                    (Err(e.to_string()), busy)
                }
            })
        };
        let wiki = async {
            if which == Sources::Products {
                None
            } else {
                self.search_wikimedia(query, lang).await
            }
        };
        let (products, wiki) = tokio::join!(products, wiki);
        let outcome = |r: Result<Vec<wikimedia::Hit>, FetchError>| match r {
            Ok(hits) => (Ok(Some(hits)), false),
            Err(e) => {
                let busy = matches!(e, FetchError::RateLimited(_));
                (Err(e.to_string()), busy)
            }
        };
        let (lead, files) = match wiki {
            Some((lead, files)) => (Some(outcome(lead)), Some(outcome(files))),
            None => (None, None),
        };

        let mut sources = Vec::new();
        let mut candidates = Vec::new();
        // Encyclopedia lead images first, then products, then Commons files.
        let mut lead_files = Vec::new();
        if let Some((r, busy)) = lead {
            let (hits, st) = status("Wikipedia", r, busy);
            sources.push(st);
            for hit in hits {
                lead_files.push(hit.file.replace('_', " "));
                candidates.push(CandidateView {
                    title: hit.title.clone(),
                    subtitle: None,
                    source: "Wikipedia",
                    token: self.remember(Candidate::Wiki(hit)),
                });
            }
        }
        if let Some((r, busy)) = products {
            let (hits, st) = status("Open Food Facts", r, busy);
            sources.push(st);
            for hit in hits {
                candidates.push(CandidateView {
                    title: hit.name.clone(),
                    subtitle: details(hit.brand.as_deref(), hit.quantity.as_deref()),
                    source: "Open Food Facts",
                    token: self.remember(Candidate::Product(hit)),
                });
            }
        }
        if let Some((r, busy)) = files {
            let (hits, st) = status("Wikimedia Commons", r, busy);
            sources.push(st);
            for hit in hits.into_iter().take(6) {
                if lead_files.contains(&hit.file.replace('_', " ")) {
                    continue;
                }
                candidates.push(CandidateView {
                    title: hit.title.clone(),
                    subtitle: None,
                    source: "Wikimedia Commons",
                    token: self.remember(Candidate::Wiki(hit)),
                });
            }
        }
        Ok(SearchResult {
            candidates,
            sources,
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
