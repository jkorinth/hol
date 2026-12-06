// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Product lookup by barcode via Open Food Facts.
//!
//! The server makes these requests, not the browser: the web UI's CSP stays
//! same-origin only, and users' addresses are not sent to a third party.
//! Clients send nothing but a barcode; every URL the server fetches comes
//! from configuration or from Open Food Facts and is checked against an
//! allowlist, so the endpoint cannot be used to reach other hosts (SSRF).

use std::time::Duration;

use bytes::Bytes;
use reqwest::{Client, Url, redirect};
use serde::{Deserialize, Serialize};

/// Hosts images may be downloaded from, besides the configured base URL.
const IMAGE_HOSTS: [&str; 2] = ["images.openfoodfacts.org", "static.openfoodfacts.org"];
const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_JSON: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("barcode must have 8 to 14 digits")]
    InvalidBarcode,
    #[error("product database not reachable")]
    Upstream,
    #[error("response too large")]
    TooLarge,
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

#[derive(Clone)]
pub struct Lookup {
    client: Client,
    base: Url,
}

impl Lookup {
    pub fn new(base: &str) -> anyhow::Result<Self> {
        let client = Client::builder()
            .user_agent(concat!(
                "hol/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/jkorinth/hol)"
            ))
            .timeout(TIMEOUT)
            .redirect(redirect::Policy::none())
            .https_only(!base.starts_with("http://"))
            .build()?;
        Ok(Self {
            client,
            base: Url::parse(base)?,
        })
    }

    fn image_allowed(&self, url: &Url) -> bool {
        let same_origin = url.origin() == self.base.origin();
        let off_host = url.scheme() == "https"
            && url.port().is_none()
            && url.host_str().is_some_and(|h| IMAGE_HOSTS.contains(&h));
        same_origin || off_host
    }

    async fn get(&self, url: Url, limit: usize) -> Result<Option<Bytes>, LookupError> {
        let mut res = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| LookupError::Upstream)?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !res.status().is_success() {
            return Err(LookupError::Upstream);
        }
        if res.content_length().is_some_and(|n| n > limit as u64) {
            return Err(LookupError::TooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| LookupError::Upstream)? {
            if body.len() + chunk.len() > limit {
                return Err(LookupError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Some(body.into()))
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
            .map_err(|_| LookupError::Upstream)?;
        url.query_pairs_mut().append_pair(
            "fields",
            "product_name,product_name_de,product_name_en,brands,quantity,image_front_url",
        );
        let Some(body) = self.get(url, MAX_JSON).await? else {
            return Ok(None);
        };
        let res: OffResponse = serde_json::from_slice(&body).map_err(|_| LookupError::Upstream)?;
        let Some(p) = res.product.filter(|_| res.status == 1) else {
            return Ok(None);
        };
        let localized = match lang {
            "de" => p.product_name_de,
            "en" => p.product_name_en,
            _ => None,
        };
        let image = p
            .image_front_url
            .and_then(|u| Url::parse(&u).ok())
            .filter(|u| self.image_allowed(u));
        let product = Product {
            barcode: barcode.to_owned(),
            name: non_empty(localized).or(non_empty(p.product_name)),
            // "Brand A, Brand B" -> "Brand A"
            brand: non_empty(
                p.brands
                    .map(|b| b.split(',').next().unwrap_or("").to_owned()),
            ),
            quantity: non_empty(p.quantity),
            image: image.is_some(),
        };
        Ok(Some((product, image)))
    }

    /// Downloads a product image found by [`Lookup::product`].
    pub async fn image(&self, url: Url) -> Result<Option<Bytes>, LookupError> {
        if !self.image_allowed(&url) {
            return Err(LookupError::Upstream);
        }
        self.get(url, crate::images::MAX_UPLOAD).await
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
        let l = Lookup::new("https://world.openfoodfacts.org").unwrap();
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
