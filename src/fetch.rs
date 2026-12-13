// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Outgoing HTTP requests to external data sources, with the same limits for
//! all of them: identifying User-Agent, timeouts, no redirects, size caps,
//! and backing off when a source asks us to.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use reqwest::{Client, StatusCode, Url, redirect};

pub const TIMEOUT: Duration = Duration::from_secs(8);
/// Pause after a 429 or 503 without a usable `Retry-After`.
const DEFAULT_BACKOFF: Duration = Duration::from_mins(1);
const MAX_BACKOFF: Duration = Duration::from_mins(15);

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// Not reachable or not usable; the text says why, for logs and
    /// diagnostics.
    #[error("{0}")]
    Upstream(String),
    #[error("{0}: response too large")]
    TooLarge(String),
    /// The source asked us to slow down; no request was made or it was
    /// refused.
    #[error("{0}: rate limited, retry later")]
    RateLimited(String),
}

#[derive(Clone)]
pub struct Fetcher {
    client: Client,
    /// No requests before this instant, after a 429 or 503.
    paused_until: Arc<Mutex<Option<Instant>>>,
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

fn host(url: &Url) -> String {
    url.host_str().unwrap_or("?").to_owned()
}

fn describe(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "connection failed"
    } else if e.is_body() || e.is_decode() {
        "broken response"
    } else {
        "request failed"
    }
}

/// A single line of a response body, for error messages.
fn excerpt(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(200).collect()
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
        Ok(Self {
            client,
            paused_until: Arc::default(),
        })
    }

    fn paused(&self) -> bool {
        let mut p = self
            .paused_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match *p {
            Some(t) if Instant::now() < t => true,
            Some(_) => {
                *p = None;
                false
            }
            None => false,
        }
    }

    fn pause(&self, res: &reqwest::Response) {
        let wait = res
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map_or(DEFAULT_BACKOFF, Duration::from_secs)
            .min(MAX_BACKOFF);
        *self
            .paused_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now() + wait);
        tracing::warn!(host = %host(res.url()), seconds = wait.as_secs(), "source asked to slow down");
    }

    /// GETs `url` with a body limit and the default timeout. `Ok(None)` on
    /// 404.
    pub async fn get(&self, url: Url, limit: usize) -> Result<Option<Bytes>, FetchError> {
        self.get_with(url, limit, TIMEOUT).await
    }

    /// Like [`Fetcher::get`] with a custom timeout.
    pub async fn get_with(
        &self,
        url: Url,
        limit: usize,
        timeout: Duration,
    ) -> Result<Option<Bytes>, FetchError> {
        let h = host(&url);
        let path = url.path().to_owned();
        let start = Instant::now();
        if self.paused() {
            return Err(FetchError::RateLimited(h));
        }
        let mut res = self
            .client
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| FetchError::Upstream(format!("{h}: {}", describe(&e))))?;
        let status = res.status();
        tracing::debug!(
            host = %h,
            path,
            status = status.as_u16(),
            ms = start.elapsed().as_millis(),
            "fetched"
        );
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE {
            self.pause(&res);
            return Err(FetchError::RateLimited(h));
        }
        if !status.is_success() {
            // Sources explain refusals (e.g. a User-Agent policy) in the body.
            let body = res.bytes().await.unwrap_or_default();
            return Err(FetchError::Upstream(format!(
                "{h}: HTTP {} {}",
                status.as_u16(),
                excerpt(&body[..body.len().min(4096)])
            )));
        }
        if res.content_length().is_some_and(|n| n > limit as u64) {
            return Err(FetchError::TooLarge(h));
        }
        let mut body = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|e| FetchError::Upstream(format!("{h}: {}", describe(&e))))?
        {
            if body.len() + chunk.len() > limit {
                return Err(FetchError::TooLarge(h));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Some(body.into()))
    }
}

/// Largest accepted site icon.
pub const MAX_ICON: usize = 256 * 1024;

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

    #[test]
    fn excerpt_is_one_short_line() {
        let e = excerpt(b"Please set a user-agent\n and respect\n\n our policy");
        assert_eq!(e, "Please set a user-agent and respect our policy");
        assert_eq!(excerpt(&[b'x'; 500]).len(), 200);
    }
}
