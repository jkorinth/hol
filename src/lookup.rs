// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Product lookup by barcode via Open Food Facts.
//!
//! The server makes these requests, not the browser: the web UI's CSP stays
//! same-origin only, and users' addresses are not sent to a third party.
//! Clients send nothing but a barcode; every URL the server fetches comes
//! from configuration or from Open Food Facts and is checked against an
//! allowlist, so the endpoint cannot be used to reach other hosts (SSRF).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::fetch::{self, FetchError, Fetcher};
use crate::images::Source;

/// Hosts images may be downloaded from, besides the configured base URL.
const IMAGE_HOSTS: [&str; 2] = ["images.openfoodfacts.org", "static.openfoodfacts.org"];
const MAX_JSON: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("barcode must have 8 to 14 digits")]
    InvalidBarcode,
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("invalid response from the product database")]
    Invalid,
}

/// What the client gets to see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Product {
    pub barcode: String,
    pub name: Option<String>,
    pub brand: Option<String>,
    pub quantity: Option<String>,
    /// Whether an image can be imported.
    pub image: bool,
}

#[derive(Deserialize)]
struct OffResponse {
    status: i64,
    product: Option<OffProduct>,
}

#[derive(Deserialize)]
struct OffProduct {
    product_name: Option<String>,
    product_name_de: Option<String>,
    product_name_en: Option<String>,
    brands: Option<String>,
    quantity: Option<String>,
    image_front_url: Option<String>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

pub fn validate_barcode(barcode: &str) -> Result<(), LookupError> {
    if (8..=14).contains(&barcode.len()) && barcode.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(LookupError::InvalidBarcode)
    }
}

/// A search hit with an image.
#[derive(Clone, Debug)]
pub struct Hit {
    pub barcode: String,
    pub name: String,
    pub brand: Option<String>,
    pub quantity: Option<String>,
    pub thumb: Url,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    products: Vec<SearchProduct>,
}

#[derive(Deserialize)]
struct SearchProduct {
    code: Option<String>,
    #[serde(flatten)]
    product: OffProduct,
    image_front_small_url: Option<String>,
}

/// Open Food Facts' full-text search regularly takes several seconds.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);

/// Open Food Facts allows 10 searches per minute; stay below.
const SEARCHES_PER_MINUTE: usize = 8;

#[derive(Clone)]
pub struct Lookup {
    fetch: Fetcher,
    base: Url,
    searches: Arc<Mutex<VecDeque<Instant>>>,
}

impl Lookup {
    pub fn new(base: &str, contact: Option<&str>) -> anyhow::Result<Self> {
        Ok(Self {
            fetch: Fetcher::new(contact, !base.starts_with("http://"))?,
            base: Url::parse(base)?,
            searches: Arc::default(),
        })
    }

    fn image_allowed(&self, url: &Url) -> bool {
        fetch::allowed(url, &IMAGE_HOSTS, &self.base)
    }

    async fn get(&self, url: Url, limit: usize) -> Result<Option<Bytes>, LookupError> {
        Ok(self.fetch.get(url, limit).await?)
    }

    fn name(p: &mut OffProduct, lang: &str) -> Option<String> {
        let localized = match lang {
            "de" => p.product_name_de.take(),
            "en" => p.product_name_en.take(),
            _ => None,
        };
        non_empty(localized).or(non_empty(p.product_name.take()))
    }

    /// "Brand A, Brand B" -> "Brand A"
    fn brand(p: &mut OffProduct) -> Option<String> {
        non_empty(
            p.brands
                .take()
                .map(|b| b.split(',').next().unwrap_or("").to_owned()),
        )
    }

    /// Looks up a product. `lang` picks a localized name when available.
    pub async fn product(
        &self,
        barcode: &str,
        lang: &str,
    ) -> Result<Option<(Product, Option<Url>)>, LookupError> {
        validate_barcode(barcode)?;
        let mut url = self
            .base
            .join(&format!("api/v2/product/{barcode}"))
            .map_err(|_| LookupError::Invalid)?;
        url.query_pairs_mut().append_pair(
            "fields",
            "product_name,product_name_de,product_name_en,brands,quantity,image_front_url",
        );
        let Some(body) = self.get(url, MAX_JSON).await? else {
            return Ok(None);
        };
        let res: OffResponse = serde_json::from_slice(&body).map_err(|_| LookupError::Invalid)?;
        let Some(mut p) = res.product.filter(|_| res.status == 1) else {
            return Ok(None);
        };
        let image = p
            .image_front_url
            .take()
            .and_then(|u| Url::parse(&u).ok())
            .filter(|u| self.image_allowed(u));
        let product = Product {
            barcode: barcode.to_owned(),
            name: Self::name(&mut p, lang),
            brand: Self::brand(&mut p),
            quantity: non_empty(p.quantity.take()),
            image: image.is_some(),
        };
        Ok(Some((product, image)))
    }

    /// Products matching `query` that have an image. Returns nothing when
    /// the search budget for this minute is used up.
    pub async fn search(&self, query: &str, lang: &str) -> Result<Option<Vec<Hit>>, LookupError> {
        {
            let mut s = self
                .searches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while s
                .front()
                .is_some_and(|t| t.elapsed() > Duration::from_mins(1))
            {
                s.pop_front();
            }
            if s.len() >= SEARCHES_PER_MINUTE {
                return Ok(None);
            }
            s.push_back(Instant::now());
        }
        let mut url = self
            .base
            .join("cgi/search.pl")
            .map_err(|_| LookupError::Invalid)?;
        url.query_pairs_mut()
            .append_pair("search_terms", query)
            .append_pair("search_simple", "1")
            .append_pair("action", "process")
            .append_pair("json", "1")
            .append_pair("page_size", "8")
            .append_pair("lc", lang)
            .append_pair(
                "fields",
                "code,product_name,product_name_de,product_name_en,brands,quantity,\
                 image_front_small_url",
            );
        // The full-text search is often slow.
        let Some(body) = self.fetch.get_with(url, MAX_JSON, SEARCH_TIMEOUT).await? else {
            return Err(LookupError::Fetch(FetchError::Upstream(
                "open food facts: search not found (404)".into(),
            )));
        };
        let res: SearchResponse =
            serde_json::from_slice(&body).map_err(|_| LookupError::Invalid)?;
        let found = res.products.len();
        let hits: Vec<Hit> = res
            .products
            .into_iter()
            .filter_map(|mut p| {
                let barcode = p.code.filter(|c| validate_barcode(c).is_ok())?;
                let thumb = p
                    .image_front_small_url
                    .and_then(|u| Url::parse(&u).ok())
                    .filter(|u| self.image_allowed(u))?;
                Some(Hit {
                    name: Self::name(&mut p.product, lang)?,
                    brand: Self::brand(&mut p.product),
                    quantity: non_empty(p.product.quantity.take()),
                    barcode,
                    thumb,
                })
            })
            .collect();
        tracing::info!(
            products = found,
            with_image = hits.len(),
            "open food facts search answered"
        );
        Ok(Some(hits))
    }

    /// The Open Food Facts icon, as served by the site.
    pub async fn icon(&self) -> Result<Option<Bytes>, LookupError> {
        let url = self
            .base
            .join("favicon.ico")
            .map_err(|_| LookupError::Invalid)?;
        Ok(self.fetch.get(url, fetch::MAX_ICON).await?)
    }

    /// Downloads an image from an Open Food Facts URL.
    pub async fn image(&self, url: Url) -> Result<Option<Bytes>, LookupError> {
        if !self.image_allowed(&url) {
            return Err(LookupError::Invalid);
        }
        self.get(url, crate::images::MAX_UPLOAD).await
    }

    /// Where to credit images of a product.
    #[must_use]
    pub fn source(&self, barcode: &str) -> Source {
        Source {
            source: "Open Food Facts".into(),
            author: Some("Open Food Facts contributors".into()),
            license: Some("CC BY-SA 3.0".into()),
            license_url: Some("https://creativecommons.org/licenses/by-sa/3.0/".into()),
            // Packaging shows brands and designs.
            restrictions: vec!["trademarked".into()],
            url: self
                .base
                .join(&format!("product/{barcode}"))
                .ok()
                .map(String::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barcodes() {
        for ok in ["40000000", "4006381333931", "12345678901234"] {
            assert!(validate_barcode(ok).is_ok(), "{ok}");
        }
        for bad in [
            "1234567",
            "123456789012345",
            "4006381333931/../x",
            "abcdefgh",
            "",
        ] {
            assert!(validate_barcode(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn image_allowlist() {
        let l = Lookup::new("https://world.openfoodfacts.org", None).unwrap();
        let ok = |u: &str| l.image_allowed(&Url::parse(u).unwrap());
        assert!(ok(
            "https://images.openfoodfacts.org/images/products/400/front.jpg"
        ));
        assert!(ok("https://world.openfoodfacts.org/x.jpg"));
        assert!(!ok("http://images.openfoodfacts.org/x.jpg"));
        assert!(!ok("https://images.openfoodfacts.org:8443/x.jpg"));
        assert!(!ok("https://169.254.169.254/latest/meta-data"));
        assert!(!ok("https://images.openfoodfacts.org.evil.example/x.jpg"));
        assert!(!ok("file:///etc/passwd"));
    }
}
