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
use crate::openmoji;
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
    Wikipedia,
    Commons,
    Wikidata,
    Openmoji,
}

impl Sources {
    fn wikidata(self) -> bool {
        matches!(self, Self::All | Self::Wikimedia | Self::Wikidata)
    }
    fn openmoji(self) -> bool {
        matches!(self, Self::All | Self::Openmoji)
    }
    fn lead(self) -> bool {
        matches!(self, Self::All | Self::Wikimedia | Self::Wikipedia)
    }
    fn files(self) -> bool {
        matches!(self, Self::All | Self::Wikimedia | Self::Commons)
    }
    fn products(self) -> bool {
        matches!(self, Self::All | Self::Products)
    }
}

/// An enabled image source, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SourceInfo {
    /// Value for the `source` parameter and the icon URL.
    pub id: &'static str,
    pub name: &'static str,
}

const WIKIDATA: SourceInfo = SourceInfo {
    id: "wikidata",
    name: "Wikidata",
};
const OPENMOJI: SourceInfo = SourceInfo {
    id: "openmoji",
    name: "OpenMoji",
};
/// Graphic shown as the `OpenMoji` source icon (shopping cart); must be in
/// `assets/openmoji/update.py`.
const OPENMOJI_ICON: &str = "1F6D2";
const WIKIPEDIA: SourceInfo = SourceInfo {
    id: "wikipedia",
    name: "Wikipedia",
};
const PRODUCTS: SourceInfo = SourceInfo {
    id: "products",
    name: "Open Food Facts",
};
const COMMONS: SourceInfo = SourceInfo {
    id: "commons",
    name: "Wikimedia Commons",
};

/// Icons are fetched once; failures are retried after this time.
const ICON_RETRY: Duration = Duration::from_hours(1);

#[derive(Clone)]
enum Candidate {
    Product(lookup::Hit),
    Wiki(wikimedia::Hit),
    Emoji(&'static openmoji::Emoji),
}

#[derive(Debug, Serialize)]
pub struct CandidateView {
    pub token: Uuid,
    /// Same for the same image across responses (file or barcode), so
    /// clients merging separate responses can drop duplicates.
    pub key: String,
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
    pub id: &'static str,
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
    info: SourceInfo,
    result: Result<Option<Vec<T>>, String>,
    busy: bool,
    elapsed: Duration,
) -> (Vec<T>, SourceStatus) {
    let source = info.name;
    let ms = elapsed.as_millis();
    let (hits, status, error) = match result {
        Ok(Some(hits)) => (hits, Status::Ok, None),
        Ok(None) => (Vec::new(), Status::Busy, None),
        Err(e) if busy => (Vec::new(), Status::Busy, Some(e)),
        Err(e) => (Vec::new(), Status::Failed, Some(e)),
    };
    if let Some(e) = &error {
        tracing::warn!(source, ms, error = %e, "image search source failed");
    } else {
        tracing::info!(
            source,
            ms,
            ?status,
            hits = hits.len(),
            "image search source answered"
        );
    }
    let s = SourceStatus {
        id: info.id,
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
    #[error("unknown image source")]
    UnknownSource,
    #[error("no icon for this source")]
    NoIcon,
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
    /// PNG per source id, or the time fetching it failed.
    icons: Arc<Mutex<HashMap<&'static str, Result<Bytes, Instant>>>>,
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
            icons: Arc::default(),
        }
    }

    /// Always true: the bundled `OpenMoji` graphics need nothing external.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        true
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

    /// Enabled sources in display order.
    #[must_use]
    pub fn sources(&self) -> Vec<SourceInfo> {
        let mut out = Vec::new();
        if self.wiki.as_ref().is_some_and(Wikimedia::has_wikidata) {
            out.push(WIKIDATA);
        }
        if self.wiki.is_some() {
            out.push(WIKIPEDIA);
        }
        if self.lookup.is_some() {
            out.push(PRODUCTS);
        }
        if self.wiki.is_some() {
            out.push(COMMONS);
        }
        out.push(OPENMOJI);
        out
    }

    /// Commons files, searched with the English title of the best matching
    /// article first (Commons files are mostly described in English), then
    /// with the original term.
    async fn search_files(
        w: &Wikimedia,
        query: &str,
        lead: Option<&wikimedia::WikipediaResult>,
    ) -> WikiResult {
        let mut terms = Vec::new();
        if let Some(t) = lead.and_then(|r| r.english.first()) {
            terms.push(t.clone());
        }
        if !terms.iter().any(|t| t.eq_ignore_ascii_case(query)) {
            terms.push(query.to_owned());
        }
        let mut files: Vec<wikimedia::Hit> = Vec::new();
        for term in terms.iter().take(2) {
            for h in w.search_commons(term).await? {
                if !files.iter().any(|x| x.file == h.file) {
                    files.push(h);
                }
            }
        }
        Ok(files)
    }

    /// Searches all enabled sources. A failing source is skipped.
    pub async fn search(&self, query: &str, lang: &str) -> Result<SearchResult, SearchError> {
        self.search_in(query, lang, Sources::All).await
    }

    /// Searches some of the enabled sources. Clients query each source
    /// separately, so a slow one does not hold back the others.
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
        let start = Instant::now();
        let products = async {
            let l = self.lookup.as_ref().filter(|_| which.products())?;
            let r = match l.search(query, lang).await {
                Ok(hits) => (Ok(hits), false),
                Err(e) => {
                    let busy = matches!(e, LookupError::Fetch(FetchError::RateLimited(_)));
                    (Err(e.to_string()), busy)
                }
            };
            Some((r, start.elapsed()))
        };
        let wiki = async {
            let w = self
                .wiki
                .as_ref()
                .filter(|_| which.lead() || which.files())?;
            // Commons needs the article titles too.
            let lead = w.search_wikipedia(query, lang).await;
            let lead_time = start.elapsed();
            let files = if which.files() {
                let r = Self::search_files(w, query, lead.as_ref().ok()).await;
                Some((r, start.elapsed()))
            } else {
                None
            };
            let lead = which.lead().then(|| (lead.map(|r| r.hits), lead_time));
            Some((lead, files))
        };
        let items = async {
            let w = self
                .wiki
                .as_ref()
                .filter(|w| which.wikidata() && w.has_wikidata())?;
            Some((w.search_wikidata(query, lang).await, start.elapsed()))
        };
        let (products, wiki, items) = tokio::join!(products, wiki, items);
        let outcome = |r: WikiResult| match r {
            Ok(hits) => (Ok(Some(hits)), false),
            Err(e) => {
                let busy = matches!(e, FetchError::RateLimited(_));
                (Err(e.to_string()), busy)
            }
        };
        let (lead, files) = wiki.unwrap_or((None, None));

        let mut sources = Vec::new();
        let mut candidates = Vec::new();
        // Wikidata and encyclopedia images first, then products, then
        // Commons files, then bundled graphics.
        let mut seen = Vec::new();
        for (info, result) in [(WIKIDATA, items), (WIKIPEDIA, lead)] {
            if let Some((r, t)) = result {
                let (r, busy) = outcome(r);
                let (hits, st) = status(info, r, busy, t);
                sources.push(st);
                self.add_wiki(&mut candidates, &mut seen, info, hits);
            }
        }
        if let Some(((r, busy), t)) = products {
            let (hits, st) = status(PRODUCTS, r, busy, t);
            sources.push(st);
            for hit in hits {
                candidates.push(CandidateView {
                    key: hit.barcode.clone(),
                    title: hit.name.clone(),
                    subtitle: details(hit.brand.as_deref(), hit.quantity.as_deref()),
                    source: PRODUCTS.name,
                    token: self.remember(Candidate::Product(hit)),
                });
            }
        }
        if let Some((r, t)) = files {
            let (r, busy) = outcome(r);
            let (hits, st) = status(COMMONS, r, busy, t);
            sources.push(st);
            let hits = hits.into_iter().take(6).collect();
            self.add_wiki(&mut candidates, &mut seen, COMMONS, hits);
        }
        if which.openmoji() {
            let hits = openmoji::search(query, lang);
            let (hits, st) = status(OPENMOJI, Ok(Some(hits)), false, start.elapsed());
            sources.push(st);
            for e in hits {
                candidates.push(CandidateView {
                    key: format!("openmoji:{}", e.hexcode),
                    title: e.name(lang).to_owned(),
                    subtitle: None,
                    source: OPENMOJI.name,
                    token: self.remember(Candidate::Emoji(e)),
                });
            }
        }
        Ok(SearchResult {
            candidates,
            sources,
        })
    }

    /// Adds Wikimedia hits, skipping files already offered by a better
    /// ranked source.
    fn add_wiki(
        &self,
        out: &mut Vec<CandidateView>,
        seen: &mut Vec<String>,
        info: SourceInfo,
        hits: Vec<wikimedia::Hit>,
    ) {
        for hit in hits {
            let key = hit.file.replace('_', " ");
            if seen.contains(&key) {
                continue;
            }
            seen.push(key.clone());
            out.push(CandidateView {
                key,
                title: hit.title.clone(),
                subtitle: hit.description.clone(),
                source: info.name,
                token: self.remember(Candidate::Wiki(hit)),
            });
        }
    }

    /// The site icon of an enabled source, as a small PNG. Fetched from the
    /// source once and kept in memory.
    pub async fn icon(&self, id: &str) -> Result<Bytes, SearchError> {
        let info = self
            .sources()
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(SearchError::UnknownSource)?;
        {
            let icons = self
                .icons
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match icons.get(info.id) {
                Some(Ok(png)) => return Ok(png.clone()),
                Some(Err(at)) if at.elapsed() < ICON_RETRY => return Err(SearchError::NoIcon),
                _ => {}
            }
        }
        let result = self.fetch_icon(info).await;
        if let Err(e) = &result {
            tracing::warn!(source = info.name, error = %e, "source icon not available");
        }
        let png = result.ok();
        self.icons
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(info.id, png.clone().ok_or_else(Instant::now));
        png.ok_or(SearchError::NoIcon)
    }

    /// Fetches and re-encodes a source's icon, bypassing the cache.
    pub async fn fetch_icon(&self, info: SourceInfo) -> Result<Bytes, String> {
        let bytes = match (info.id, &self.wiki, &self.lookup) {
            ("openmoji", _, _) => openmoji::get(OPENMOJI_ICON)
                .and_then(openmoji::Emoji::png)
                .map(Bytes::from)
                .ok_or_else(|| "not rendered".to_owned())
                .map(Some),
            ("wikidata", Some(w), _) => w.wikidata_icon().await.map_err(|e| e.to_string()),
            ("wikipedia", Some(w), _) => w.wikipedia_icon().await.map_err(|e| e.to_string()),
            ("commons", Some(w), _) => w.commons_icon().await.map_err(|e| e.to_string()),
            ("products", _, Some(l)) => l.icon().await.map_err(|e| e.to_string()),
            _ => Ok(None),
        }?
        .ok_or("not found (404)")?;
        let png = tokio::task::spawn_blocking(move || images::icon(&bytes))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        Ok(png.into())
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
            Candidate::Emoji(e) => tokio::task::spawn_blocking(|| e.png())
                .await
                .map_err(|_| SearchError::Upstream)?
                .map(Bytes::from),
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
            Candidate::Emoji(e) => {
                let png = tokio::task::spawn_blocking(|| e.png())
                    .await
                    .map_err(|_| SearchError::Upstream)?
                    .ok_or(SearchError::Upstream)?;
                let id = images
                    .store_with_source(png.into(), Some(e.source()))
                    .await?;
                Ok(Imported {
                    id,
                    barcode: None,
                    details: None,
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
