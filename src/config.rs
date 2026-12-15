// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context;

/// Server configuration, read from environment variables only.
#[derive(Clone, Debug)]
pub struct Config {
    /// `HOL_BIND`, default `127.0.0.1:8080`.
    pub bind: SocketAddr,
    /// `HOL_DATABASE`, default `data/hol.db`.
    pub database: PathBuf,
    /// `HOL_IMAGE_DIR`, default `data/images`.
    pub image_dir: PathBuf,
    /// `HOL_OPEN_FOOD_FACTS_URL`, default `https://world.openfoodfacts.org`.
    /// Empty disables product lookup by barcode.
    pub open_food_facts: Option<String>,
    /// `HOL_WIKIPEDIA_URL` (with `{lang}`) and `HOL_COMMONS_URL`; image
    /// search on Wikimedia. Either one empty disables it.
    pub wikimedia: Option<(String, String)>,
    /// `HOL_WIKIDATA_URL`, default `https://www.wikidata.org`: finds the
    /// representative image of a term. Empty disables it.
    pub wikidata: Option<String>,
    /// `HOL_CONTACT`: contact sent in the User-Agent of outgoing requests,
    /// as Wikimedia asks. Optional.
    pub contact: Option<String>,
    /// `HOL_HTTPS`, default `true`: clients reach the server via HTTPS
    /// (usually through a reverse proxy). Enables `Secure` cookies and HSTS.
    /// Set to `false` only for plain HTTP inside a VPN.
    pub https: bool,
    /// `HOL_TRUSTED_PROXIES`: comma-separated addresses of reverse proxies
    /// whose `X-Forwarded-For` header names the client, e.g. `127.0.0.1,::1`.
    /// Without it, rate limits apply to the proxy's address.
    pub trusted_proxies: Vec<std::net::IpAddr>,
    /// `HOL_WEB_DIR`, default `web/dist`: the built web UI. Not served if
    /// the directory does not exist.
    pub web_dir: PathBuf,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let bind = std::env::var("HOL_BIND")
            .unwrap_or_else(|_| "127.0.0.1:8080".into())
            .parse()
            .context("HOL_BIND must be an address like 127.0.0.1:8080")?;
        let database = std::env::var_os("HOL_DATABASE")
            .map_or_else(|| PathBuf::from("data/hol.db"), PathBuf::from);
        let trusted_proxies = std::env::var("HOL_TRUSTED_PROXIES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse()
                    .with_context(|| format!("HOL_TRUSTED_PROXIES: {s:?} is not an IP address"))
            })
            .collect::<anyhow::Result<_>>()?;
        let https = match std::env::var("HOL_HTTPS").as_deref() {
            Err(_) | Ok("true" | "1") => true,
            Ok("false" | "0") => false,
            Ok(other) => anyhow::bail!("HOL_HTTPS must be true or false, not {other:?}"),
        };
        let image_dir = std::env::var_os("HOL_IMAGE_DIR")
            .map_or_else(|| PathBuf::from("data/images"), PathBuf::from);
        let open_food_facts = match std::env::var("HOL_OPEN_FOOD_FACTS_URL") {
            Err(_) => Some("https://world.openfoodfacts.org".to_owned()),
            Ok(url) if url.trim().is_empty() => None,
            Ok(url) => Some(url),
        };
        let wikipedia_url = std::env::var("HOL_WIKIPEDIA_URL")
            .unwrap_or_else(|_| "https://{lang}.wikipedia.org".to_owned());
        let commons = std::env::var("HOL_COMMONS_URL")
            .unwrap_or_else(|_| "https://commons.wikimedia.org".to_owned());
        let wikimedia = (!wikipedia_url.trim().is_empty() && !commons.trim().is_empty())
            .then_some((wikipedia_url, commons));
        let wikidata = match std::env::var("HOL_WIKIDATA_URL") {
            Err(_) => Some("https://www.wikidata.org".to_owned()),
            Ok(url) if url.trim().is_empty() => None,
            Ok(url) => Some(url),
        };
        let contact = std::env::var("HOL_CONTACT")
            .ok()
            .filter(|c| !c.trim().is_empty());
        let web_dir = std::env::var_os("HOL_WEB_DIR")
            .map_or_else(|| PathBuf::from("web/dist"), PathBuf::from);
        Ok(Self {
            bind,
            database,
            image_dir,
            open_food_facts,
            wikimedia,
            wikidata,
            contact,
            https,
            trusted_proxies,
            web_dir,
        })
    }
}
