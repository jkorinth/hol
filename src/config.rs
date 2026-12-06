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
    /// `HOL_HTTPS`, default `true`: clients reach the server via HTTPS
    /// (usually through a reverse proxy). Enables `Secure` cookies and HSTS.
    /// Set to `false` only for plain HTTP inside a VPN.
    pub https: bool,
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
        let web_dir = std::env::var_os("HOL_WEB_DIR")
            .map_or_else(|| PathBuf::from("web/dist"), PathBuf::from);
        Ok(Self {
            bind,
            database,
            image_dir,
            open_food_facts,
            https,
            web_dir,
        })
    }
}
