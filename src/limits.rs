// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Protection against abuse from the network: the client's address behind a
//! reverse proxy, and rate limits per address.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderMap;

/// The address a request comes from, after resolving trusted proxies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

/// The client's address: the peer, or, if the peer is a trusted proxy, the
/// last address in `X-Forwarded-For` that is not one. Addresses a client puts
/// into the header itself come first and are skipped.
#[must_use]
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[IpAddr]) -> IpAddr {
    if !trusted.contains(&peer) {
        return peer;
    }
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .collect::<Vec<_>>();
    for hop in forwarded.into_iter().rev() {
        match hop.parse::<IpAddr>() {
            Ok(ip) if trusted.contains(&ip) => {}
            Ok(ip) => return ip,
            // Garbage from a client: nothing left of it can be trusted.
            Err(_) => return peer,
        }
    }
    peer
}

/// The peer address of a request. Requests without one (tests) count as
/// local.
#[must_use]
pub fn peer(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |c| c.0.ip())
}

/// What a limit applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Password checks: slow on purpose, so few.
    Login,
    /// All other API requests.
    Api,
}

impl Kind {
    /// Burst size and requests per second.
    const fn rate(self) -> (f64, f64) {
        match self {
            Self::Login => (10.0, 1.0 / 6.0),
            Self::Api => (300.0, 20.0),
        }
    }
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

/// Token buckets per address and kind.
#[derive(Clone, Default)]
pub struct RateLimiter {
    buckets: Arc<Mutex<HashMap<(Kind, IpAddr), Bucket>>>,
}

/// Buckets kept before full ones are dropped.
const MAX_BUCKETS: usize = 10_000;

impl RateLimiter {
    /// Takes one request from the bucket. On `Err`, the request is refused
    /// and may be retried after the given time.
    pub fn check(&self, kind: Kind, ip: IpAddr) -> Result<(), Duration> {
        self.check_at(kind, ip, Instant::now())
    }

    fn check_at(&self, kind: Kind, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let (burst, rate) = kind.rate();
        let mut buckets = self
            .buckets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if buckets.len() >= MAX_BUCKETS {
            buckets.retain(|(k, _), b| {
                let (burst, rate) = k.rate();
                b.tokens + now.duration_since(b.at).as_secs_f64() * rate < burst
            });
        }
        let b = buckets.entry((kind, normalize(ip))).or_insert(Bucket {
            tokens: burst,
            at: now,
        });
        b.tokens = (b.tokens + now.duration_since(b.at).as_secs_f64() * rate).min(burst);
        b.at = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            Ok(())
        } else {
            Err(Duration::from_secs_f64((1.0 - b.tokens) / rate))
        }
    }
}

/// IPv6 clients usually get a whole /64, so they are limited per /64.
fn normalize(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                IpAddr::V4(v4)
            } else {
                let mut s = v6.segments();
                s[4..].fill(0);
                IpAddr::from(s)
            }
        }
    }
}

/// Counts open connections per key, e.g. `WebSocket`s per device.
#[derive(Clone, Default)]
pub struct Connections<K> {
    open: Arc<Mutex<HashMap<K, usize>>>,
}

/// Held while a connection is open.
pub struct Slot<K: Eq + std::hash::Hash + Copy> {
    open: Arc<Mutex<HashMap<K, usize>>>,
    key: K,
}

impl<K: Eq + std::hash::Hash + Copy> Connections<K> {
    /// A slot for one more connection of `key`, unless it has `max` already.
    pub fn acquire(&self, key: K, max: usize) -> Option<Slot<K>> {
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = open.entry(key).or_default();
        if *n >= max {
            return None;
        }
        *n += 1;
        Some(Slot {
            open: self.open.clone(),
            key,
        })
    }
}

impl<K: Eq + std::hash::Hash + Copy> Drop for Slot<K> {
    fn drop(&mut self) {
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = open.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(xff: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", xff.parse().unwrap());
        h
    }

    #[test]
    fn resolves_forwarded_addresses_only_from_trusted_proxies() {
        let proxy: IpAddr = "127.0.0.1".parse().unwrap();
        let client: IpAddr = "203.0.113.7".parse().unwrap();
        let trusted = [proxy];
        // Directly connected: the header is ignored.
        assert_eq!(
            client_ip(client, &headers("198.51.100.1"), &trusted),
            client
        );
        // Through the proxy: its last entry is the client.
        assert_eq!(
            client_ip(proxy, &headers("198.51.100.1, 203.0.113.7"), &trusted),
            client
        );
        assert_eq!(client_ip(proxy, &HeaderMap::new(), &trusted), proxy);
        assert_eq!(client_ip(proxy, &headers("nonsense"), &trusted), proxy);
        // No trusted proxies: never believe the header.
        assert_eq!(client_ip(proxy, &headers("203.0.113.7"), &[]), proxy);
    }

    #[test]
    fn limits_per_address_and_refills() {
        let limiter = RateLimiter::default();
        let a: IpAddr = "203.0.113.7".parse().unwrap();
        let b: IpAddr = "203.0.113.8".parse().unwrap();
        let t = Instant::now();
        for _ in 0..10 {
            limiter.check_at(Kind::Login, a, t).unwrap();
        }
        let wait = limiter.check_at(Kind::Login, a, t).unwrap_err();
        assert!(wait > Duration::from_secs(5) && wait <= Duration::from_secs(6));
        limiter.check_at(Kind::Login, b, t).unwrap();
        limiter.check_at(Kind::Api, a, t).unwrap();
        limiter
            .check_at(Kind::Login, a, t + Duration::from_secs(6))
            .unwrap();
    }

    #[test]
    fn ipv6_is_limited_per_prefix() {
        let x: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let y: IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
        assert_eq!(normalize(x), normalize(y));
        let mapped: IpAddr = "::ffff:192.0.2.1".parse().unwrap();
        assert_eq!(normalize(mapped), "192.0.2.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn counts_connections() {
        let c = Connections::default();
        let s1 = c.acquire(1, 2).unwrap();
        let _s2 = c.acquire(1, 2).unwrap();
        assert!(c.acquire(1, 2).is_none());
        drop(s1);
        assert!(c.acquire(1, 2).is_some());
    }
}
