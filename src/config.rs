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
    /// `HOL_SECURE_COOKIES`, default `true`. Set to `false` only when the
    /// server is reached over plain HTTP, e.g. inside a VPN.
    pub secure_cookies: bool,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let bind = std::env::var("HOL_BIND")
            .unwrap_or_else(|_| "127.0.0.1:8080".into())
            .parse()
            .context("HOL_BIND must be an address like 127.0.0.1:8080")?;
        let database = std::env::var_os("HOL_DATABASE")
            .map_or_else(|| PathBuf::from("data/hol.db"), PathBuf::from);
        let secure_cookies = match std::env::var("HOL_SECURE_COOKIES").as_deref() {
            Err(_) | Ok("true" | "1") => true,
            Ok("false" | "0") => false,
            Ok(other) => anyhow::bail!("HOL_SECURE_COOKIES must be true or false, not {other:?}"),
        };
        Ok(Self {
            bind,
            database,
            secure_cookies,
        })
    }
}
