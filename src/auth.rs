// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Users, passwords and device tokens.
//!
//! Users are managed with the `hol user` CLI; there is no self-registration.
//! Logging in exchanges a password for a long-lived, revocable device token.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// Prefix of every token, so leaked tokens are easy to recognize.
pub const TOKEN_PREFIX: &str = "hol_";
pub const MIN_PASSWORD: usize = 10;
pub const MAX_PASSWORD: usize = 1024;

/// Tokens unused for this long expire.
pub const TOKEN_IDLE: Duration = Duration::from_hours(90 * 24);

/// Failed logins per user name and address before that address is locked
/// out of the name for [`LOCKOUT`]. Keyed by both, so nobody can lock a user
/// out by guessing wrong on purpose.
const MAX_FAILURES: u32 = 5;
/// Failed logins per user name from all addresses together, against
/// guessing from many addresses.
const MAX_FAILURES_ALL: u32 = 50;
const LOCKOUT: Duration = Duration::from_mins(15);

/// Password checks at once. Each takes a CPU core for a while on purpose,
/// so a flood of logins must not take all of them.
static VERIFYING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
/// How long a login waits for a free check before giving up.
const VERIFY_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct User {
    pub id: Uuid,
    pub name: String,
}

/// A signed-in device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Device {
    pub id: Uuid,
    pub device: String,
    pub created_at: i64,
    pub last_used_at: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("invalid user name or password")]
    InvalidCredentials,
    #[error("too many failed attempts, try again later")]
    RateLimited,
    #[error("the server is busy, try again later")]
    Busy,
    #[error("user {0} not found")]
    UnknownUser(String),
    #[error("user {0} already exists")]
    UserExists(String),
    #[error("password must have {MIN_PASSWORD} to {MAX_PASSWORD} characters")]
    WeakPassword,
    #[error("user name must be 1 to 64 printable characters")]
    InvalidName,
    #[error("password hashing failed")]
    Hash,
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
    #[error("internal error")]
    Internal,
}

#[derive(Default)]
struct Failures {
    /// By user name and address.
    by_client: HashMap<(String, IpAddr), (u32, Instant)>,
    /// By user name only.
    by_name: HashMap<String, (u32, Instant)>,
}

#[derive(Clone)]
pub struct Auth {
    pool: SqlitePool,
    failures: Arc<Mutex<Failures>>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Oldest `last_used_at` (ms) of a token that is still valid.
fn idle_cutoff() -> i64 {
    now_ms() - i64::try_from(TOKEN_IDLE.as_millis()).unwrap_or(i64::MAX)
}

fn parse_id(s: &str) -> Result<Uuid, AuthError> {
    s.parse().map_err(|_| AuthError::Internal)
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_token() -> Result<String, AuthError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| AuthError::Internal)?;
    Ok(format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

fn validate_name(name: &str) -> Result<(), AuthError> {
    let n = name.chars().count();
    if n == 0 || n > 64 || name.trim() != name || name.chars().any(char::is_control) {
        return Err(AuthError::InvalidName);
    }
    Ok(())
}

fn validate_password(password: &str) -> Result<(), AuthError> {
    let n = password.chars().count();
    if (MIN_PASSWORD..=MAX_PASSWORD).contains(&n) {
        Ok(())
    } else {
        Err(AuthError::WeakPassword)
    }
}

async fn hash_password(password: String) -> Result<String, AuthError> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|h| h.to_string())
            .map_err(|_| AuthError::Hash)
    })
    .await
    .map_err(|_| AuthError::Internal)?
}

async fn verify_password(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
}

impl Auth {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            failures: Arc::default(),
        }
    }

    pub async fn add_user(&self, name: &str, password: &str) -> Result<User, AuthError> {
        validate_name(name)?;
        validate_password(password)?;
        let id = Uuid::now_v7();
        let hash = hash_password(password.to_owned()).await?;
        let res = sqlx::query(
            "INSERT INTO users (id, name, password_hash, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(name)
        .bind(hash)
        .bind(now_ms())
        .execute(&self.pool)
        .await;
        match res {
            Ok(_) => Ok(User {
                id,
                name: name.to_owned(),
            }),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(AuthError::UserExists(name.to_owned()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Sets a new password and revokes all of the user's tokens.
    pub async fn set_password(&self, name: &str, password: &str) -> Result<(), AuthError> {
        validate_password(password)?;
        let hash = hash_password(password.to_owned()).await?;
        let mut tx = self.pool.begin().await?;
        let id: Option<String> =
            sqlx::query("UPDATE users SET password_hash = ? WHERE name = ? RETURNING id")
                .bind(hash)
                .bind(name)
                .fetch_optional(&mut *tx)
                .await?
                .map(|r| r.get("id"));
        let id = id.ok_or_else(|| AuthError::UnknownUser(name.to_owned()))?;
        sqlx::query("DELETE FROM tokens WHERE user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes a user and all of their tokens.
    pub async fn remove_user(&self, name: &str) -> Result<(), AuthError> {
        let res = sqlx::query("DELETE FROM users WHERE name = ?")
            .bind(name)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AuthError::UnknownUser(name.to_owned()));
        }
        Ok(())
    }

    /// All users with their number of active tokens.
    pub async fn list_users(&self) -> Result<Vec<(String, i64)>, AuthError> {
        Ok(sqlx::query(
            "SELECT u.name, COUNT(t.hash) AS tokens FROM users u \
             LEFT JOIN tokens t ON t.user_id = u.id AND t.last_used_at >= ? \
             GROUP BY u.id ORDER BY u.name",
        )
        .bind(idle_cutoff())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| (r.get("name"), r.get("tokens")))
        .collect())
    }

    /// Checks a password and issues a new device token.
    pub async fn login(
        &self,
        name: &str,
        password: &str,
        device: &str,
    ) -> Result<(User, String), AuthError> {
        self.login_from(name, password, device, IpAddr::V4(Ipv4Addr::LOCALHOST))
            .await
    }

    /// Like [`Auth::login`], for a client at `client`.
    pub async fn login_from(
        &self,
        name: &str,
        password: &str,
        device: &str,
        client: IpAddr,
    ) -> Result<(User, String), AuthError> {
        let user = self.check_password(name, password, client).await?;
        let token = self.issue_token(&user, device).await?;
        Ok((user, token))
    }

    /// Checks a user's password, with lockout after failures.
    async fn check_password(
        &self,
        name: &str,
        password: &str,
        client: IpAddr,
    ) -> Result<User, AuthError> {
        // Never valid; refused before it can grow the failure maps.
        if validate_name(name).is_err() || password.chars().count() > MAX_PASSWORD {
            return Err(AuthError::InvalidCredentials);
        }
        let key = name.to_lowercase();
        if self.is_locked(&key, client) {
            return Err(AuthError::RateLimited);
        }
        let row = sqlx::query("SELECT id, name, password_hash FROM users WHERE name = ?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        // Verify against a dummy hash for unknown users to keep timing similar.
        let (user, hash) = match &row {
            Some(r) => (
                Some(User {
                    id: r
                        .get::<String, _>("id")
                        .parse()
                        .map_err(|_| AuthError::Internal)?,
                    name: r.get("name"),
                }),
                r.get::<String, _>("password_hash"),
            ),
            None => (None, dummy_hash().await),
        };
        let ok = {
            let _permit = tokio::time::timeout(VERIFY_WAIT, VERIFYING.acquire())
                .await
                .map_err(|_| AuthError::Busy)?
                .map_err(|_| AuthError::Internal)?;
            verify_password(password.to_owned(), hash).await
        };
        let Some(user) = user.filter(|_| ok) else {
            self.record_failure(key, client);
            return Err(AuthError::InvalidCredentials);
        };
        self.clear_failures(&key, client);
        Ok(user)
    }

    async fn issue_token(&self, user: &User, device: &str) -> Result<String, AuthError> {
        sqlx::query("DELETE FROM tokens WHERE last_used_at < ?")
            .bind(idle_cutoff())
            .execute(&self.pool)
            .await?;
        let token = new_token()?;
        let now = now_ms();
        let device: String = device.trim().chars().take(100).collect();
        sqlx::query(
            "INSERT INTO tokens (hash, id, user_id, device, created_at, last_used_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(token_hash(&token))
        .bind(Uuid::now_v7().to_string())
        .bind(user.id.to_string())
        .bind(if device.is_empty() {
            "unknown"
        } else {
            &device
        })
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(token)
    }

    /// Changes a signed-in user's password after checking the current one,
    /// and signs out all of their other devices.
    pub async fn change_password(
        &self,
        user: &User,
        current: &str,
        new: &str,
        keep: Uuid,
        client: IpAddr,
    ) -> Result<(), AuthError> {
        validate_password(new)?;
        self.check_password(&user.name, current, client).await?;
        let hash = hash_password(new.to_owned()).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
            .bind(hash)
            .bind(user.id.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM tokens WHERE user_id = ? AND id != ?")
            .bind(user.id.to_string())
            .bind(keep.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Resolves a token to its user and device ID. Expired tokens are
    /// rejected; valid ones have their idle timer reset.
    pub async fn authenticate(&self, token: &str) -> Result<Option<(User, Uuid)>, AuthError> {
        if !token.starts_with(TOKEN_PREFIX) {
            return Ok(None);
        }
        let row = sqlx::query(
            "UPDATE tokens SET last_used_at = ? WHERE hash = ? AND last_used_at >= ? \
             RETURNING id AS device_id, \
                       (SELECT id FROM users WHERE id = tokens.user_id) AS id, \
                       (SELECT name FROM users WHERE id = tokens.user_id) AS name",
        )
        .bind(now_ms())
        .bind(token_hash(token))
        .bind(idle_cutoff())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some((
            User {
                id: parse_id(&row.get::<String, _>("id"))?,
                name: row.get("name"),
            },
            parse_id(&row.get::<String, _>("device_id"))?,
        )))
    }

    async fn user_id(&self, name: &str) -> Result<Uuid, AuthError> {
        let id: Option<String> = sqlx::query("SELECT id FROM users WHERE name = ?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?
            .map(|r| r.get("id"));
        parse_id(&id.ok_or_else(|| AuthError::UnknownUser(name.to_owned()))?)
    }

    /// Signed-in devices of a user, most recently used first.
    pub async fn devices(&self, user: Uuid) -> Result<Vec<Device>, AuthError> {
        sqlx::query(
            "SELECT id, device, created_at, last_used_at FROM tokens \
             WHERE user_id = ? AND last_used_at >= ? ORDER BY last_used_at DESC",
        )
        .bind(user.to_string())
        .bind(idle_cutoff())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok(Device {
                id: parse_id(&r.get::<String, _>("id"))?,
                device: r.get("device"),
                created_at: r.get("created_at"),
                last_used_at: r.get("last_used_at"),
            })
        })
        .collect()
    }

    /// Like [`Auth::devices`], by user name.
    pub async fn devices_of(&self, name: &str) -> Result<Vec<Device>, AuthError> {
        self.devices(self.user_id(name).await?).await
    }

    /// Signs out one device of a user. Returns whether it existed.
    pub async fn revoke_device(&self, user: Uuid, device: Uuid) -> Result<bool, AuthError> {
        let res = sqlx::query("DELETE FROM tokens WHERE user_id = ? AND id = ?")
            .bind(user.to_string())
            .bind(device.to_string())
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Like [`Auth::revoke_device`], by user name.
    pub async fn revoke_device_of(&self, name: &str, device: Uuid) -> Result<bool, AuthError> {
        self.revoke_device(self.user_id(name).await?, device).await
    }

    pub async fn revoke(&self, token: &str) -> Result<(), AuthError> {
        sqlx::query("DELETE FROM tokens WHERE hash = ?")
            .bind(token_hash(token))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    fn is_locked(&self, key: &str, client: IpAddr) -> bool {
        let f = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let locked = |n: u32, max: u32, since: &Instant| n >= max && since.elapsed() < LOCKOUT;
        f.by_client
            .get(&(key.to_owned(), client))
            .is_some_and(|(n, since)| locked(*n, MAX_FAILURES, since))
            || f.by_name
                .get(key)
                .is_some_and(|(n, since)| locked(*n, MAX_FAILURES_ALL, since))
    }

    fn record_failure(&self, key: String, client: IpAddr) {
        let mut f = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.by_client
            .retain(|_, (_, since)| since.elapsed() < LOCKOUT);
        f.by_name.retain(|_, (_, since)| since.elapsed() < LOCKOUT);
        f.by_client
            .entry((key.clone(), client))
            .or_insert((0, Instant::now()))
            .0 += 1;
        f.by_name.entry(key).or_insert((0, Instant::now())).0 += 1;
    }

    /// After a successful login, only this address is trusted again.
    fn clear_failures(&self, key: &str, client: IpAddr) {
        let mut f = self
            .failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.by_client.remove(&(key.to_owned(), client));
    }
}

async fn dummy_hash() -> String {
    static DUMMY: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    DUMMY
        .get_or_init(|| async {
            hash_password("dummy-password-for-timing".into())
                .await
                .unwrap_or_default()
        })
        .await
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn auth() -> Auth {
        Auth::new(crate::db::in_memory().await.unwrap())
    }

    #[tokio::test]
    async fn login_authenticate_revoke() {
        let auth = auth().await;
        let user = auth.add_user("alice", "correct horse").await.unwrap();
        let (who, token) = auth.login("Alice", "correct horse", "phone").await.unwrap();
        assert_eq!(who, user);
        assert!(token.starts_with(TOKEN_PREFIX));
        let (who, device) = auth.authenticate(&token).await.unwrap().unwrap();
        assert_eq!(who, user);
        assert_eq!(auth.devices(user.id).await.unwrap()[0].id, device);
        auth.revoke(&token).await.unwrap();
        assert_eq!(auth.authenticate(&token).await.unwrap(), None);
    }

    #[tokio::test]
    async fn idle_tokens_expire() {
        let auth = auth().await;
        let user = auth.add_user("alice", "correct horse").await.unwrap();
        let (_, token) = auth.login("alice", "correct horse", "phone").await.unwrap();
        sqlx::query("UPDATE tokens SET last_used_at = ?")
            .bind(idle_cutoff() - 1000)
            .execute(&auth.pool)
            .await
            .unwrap();
        assert_eq!(auth.authenticate(&token).await.unwrap(), None);
        assert!(auth.devices(user.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn revoke_single_device() {
        let auth = auth().await;
        let user = auth.add_user("alice", "correct horse").await.unwrap();
        let (_, phone) = auth.login("alice", "correct horse", "phone").await.unwrap();
        let (_, web) = auth.login("alice", "correct horse", "web").await.unwrap();
        let (_, phone_id) = auth.authenticate(&phone).await.unwrap().unwrap();
        assert!(auth.revoke_device_of("alice", phone_id).await.unwrap());
        assert!(!auth.revoke_device(user.id, phone_id).await.unwrap());
        assert_eq!(auth.authenticate(&phone).await.unwrap(), None);
        assert!(auth.authenticate(&web).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn password_change_revokes_tokens() {
        let auth = auth().await;
        auth.add_user("alice", "correct horse").await.unwrap();
        let (_, token) = auth.login("alice", "correct horse", "phone").await.unwrap();
        auth.set_password("alice", "battery staple").await.unwrap();
        assert_eq!(auth.authenticate(&token).await.unwrap(), None);
        assert!(auth.login("alice", "correct horse", "x").await.is_err());
        assert!(auth.login("alice", "battery staple", "x").await.is_ok());
    }

    #[tokio::test]
    async fn lockout_after_failures() {
        let auth = auth().await;
        auth.add_user("alice", "correct horse").await.unwrap();
        for _ in 0..MAX_FAILURES {
            assert!(matches!(
                auth.login("alice", "wrong password", "x").await,
                Err(AuthError::InvalidCredentials)
            ));
        }
        assert!(matches!(
            auth.login("alice", "correct horse", "x").await,
            Err(AuthError::RateLimited)
        ));
        // Another address is not locked out by these failures.
        let other: IpAddr = "203.0.113.9".parse().unwrap();
        auth.login_from("alice", "correct horse", "x", other)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn oversized_input_is_not_recorded() {
        let auth = auth().await;
        let long = "x".repeat(MAX_PASSWORD + 1);
        assert!(matches!(
            auth.login(&long, "wrong password", "x").await,
            Err(AuthError::InvalidCredentials)
        ));
        assert!(matches!(
            auth.login("alice", &long, "x").await,
            Err(AuthError::InvalidCredentials)
        ));
        let f = auth.failures.lock().unwrap();
        assert!(f.by_client.is_empty() && f.by_name.is_empty());
    }

    #[tokio::test]
    async fn change_password_keeps_this_device() {
        let auth = auth().await;
        auth.add_user("alice", "correct horse").await.unwrap();
        let (user, here) = auth.login("alice", "correct horse", "phone").await.unwrap();
        let (_, there) = auth
            .login("alice", "correct horse", "laptop")
            .await
            .unwrap();
        let (_, device) = auth.authenticate(&here).await.unwrap().unwrap();
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        assert!(matches!(
            auth.change_password(&user, "wrong password", "battery staple", device, ip)
                .await,
            Err(AuthError::InvalidCredentials)
        ));
        assert!(matches!(
            auth.change_password(&user, "correct horse", "short", device, ip)
                .await,
            Err(AuthError::WeakPassword)
        ));
        auth.change_password(&user, "correct horse", "battery staple", device, ip)
            .await
            .unwrap();
        assert!(auth.authenticate(&here).await.unwrap().is_some());
        assert!(auth.authenticate(&there).await.unwrap().is_none());
        auth.login("alice", "battery staple", "x").await.unwrap();
    }

    #[tokio::test]
    async fn rejects_bad_input() {
        let auth = auth().await;
        assert!(matches!(
            auth.add_user("bob", "short").await,
            Err(AuthError::WeakPassword)
        ));
        assert!(matches!(
            auth.add_user(" bob", "long enough pw").await,
            Err(AuthError::InvalidName)
        ));
        auth.add_user("bob", "long enough pw").await.unwrap();
        assert!(matches!(
            auth.add_user("BOB", "long enough pw").await,
            Err(AuthError::UserExists(_))
        ));
    }
}
