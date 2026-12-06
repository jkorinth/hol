// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Outgoing HTTP requests to external data sources, with the same limits for
//! all of them: identifying User-Agent, timeouts, no redirects, size caps.

use std::time::Duration;

use bytes::Bytes;
use reqwest::{Client, Url, redirect};

const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("external source not reachable")]
    Upstream,
    #[error("response too large")]
    TooLarge,
}

#[derive(Clone)]
pub struct Fetcher {
    client: Client,
}

/// `hol/<version> (+<repo>; <contact>)`, as Wikimedia's User-Agent policy
/// asks. The contact comes from configuration, never from the repository.
fn user_agent(contact: Option<&str>) -> String {
    let base = concat!(
        "hol/",
        env!("CARGO_PKG_VERSION"),
        " (+https://github.com/jkorinth/hol"
    );
    match contact.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!("{base}; {c})"),
        None => format!("{base})"),
    }
}

impl Fetcher {
    /// `https_only` should be true except for local test servers.
    pub fn new(contact: Option<&str>, https_only: bool) -> anyhow::Result<Self> {
        let client = Client::builder()
            .user_agent(user_agent(contact))
            .timeout(TIMEOUT)
            .redirect(redirect::Policy::none())
            .https_only(https_only)
            .build()?;
        Ok(Self { client })
    }

    /// GETs `url` with a body limit. `Ok(None)` on 404.
    pub async fn get(&self, url: Url, limit: usize) -> Result<Option<Bytes>, FetchError> {
        let mut res = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| FetchError::Upstream)?;
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !res.status().is_success() {
            return Err(FetchError::Upstream);
        }
        if res.content_length().is_some_and(|n| n > limit as u64) {
            return Err(FetchError::TooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| FetchError::Upstream)? {
            if body.len() + chunk.len() > limit {
                return Err(FetchError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Some(body.into()))
    }
}

/// Whether `url` is HTTPS on the default port of one of `hosts`, or has the
/// same origin as `base` (used for local test servers).
#[must_use]
pub fn allowed(url: &Url, hosts: &[&str], base: &Url) -> bool {
    let listed = url.scheme() == "https"
        && url.port().is_none()
        && url.host_str().is_some_and(|h| hosts.contains(&h));
    listed || url.origin() == base.origin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_contact_is_optional() {
        assert!(user_agent(None).ends_with("hol)"));
        assert!(user_agent(Some("  ")).ends_with("hol)"));
        assert!(user_agent(Some("admin@example.org")).ends_with("; admin@example.org)"));
    }
}
