// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use hol_core::{ApplyError, Envelope, OP_VERSION, OpId, STATE_VERSION, State, Timestamp};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow};
use sqlx::{Row, SqlitePool};
use tokio::sync::{Mutex, broadcast};

/// Default number of ops between state snapshots.
pub const SNAPSHOT_EVERY: i64 = 500;

/// An op as accepted by the server, with its position in the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoggedOp {
    pub seq: i64,
    pub at: Timestamp,
    #[serde(flatten)]
    pub envelope: Envelope,
}

#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    #[error(transparent)]
    Rejected(#[from] ApplyError),
    #[error("storage error")]
    Storage(#[from] sqlx::Error),
}

struct Inner {
    state: State,
    seq: i64,
    last_at: Timestamp,
    snapshot_seq: i64,
}

/// The op log: persists ops, keeps the materialized state and broadcasts
/// accepted ops to subscribers.
#[derive(Clone)]
pub struct Log {
    pool: SqlitePool,
    inner: Arc<Mutex<Inner>>,
    tx: broadcast::Sender<LoggedOp>,
    snapshot_every: i64,
}

fn now() -> Timestamp {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Timestamp(ms)
}

fn decode_err(e: impl std::error::Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(e))
}

impl Log {
    /// Opens (or creates) the database file at `path`.
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        Self::open_with(path, SNAPSHOT_EVERY).await
    }

    /// Like [`Log::open`], writing a snapshot every `snapshot_every` ops.
    pub async fn open_with(path: &Path, snapshot_every: i64) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let pool = SqlitePoolOptions::new().connect_with(opts).await?;
        Self::with_pool(pool, snapshot_every).await
    }

    /// An in-memory log, for tests.
    pub async fn in_memory() -> anyhow::Result<Self> {
        let opts = SqliteConnectOptions::new().in_memory(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await?;
        Self::with_pool(pool, SNAPSHOT_EVERY).await
    }

    async fn with_pool(pool: SqlitePool, snapshot_every: i64) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;

        let (state, snapshot_seq) = load_snapshot(&pool).await?.unwrap_or_default();
        let mut inner = Inner {
            state,
            seq: snapshot_seq,
            last_at: Timestamp(0),
            snapshot_seq,
        };
        let ops = fetch_since(&pool, snapshot_seq, i64::MAX).await?;
        for op in &ops {
            inner
                .state
                .apply(&op.envelope.op, op.at)
                .with_context(|| format!("replaying op {}", op.seq))?;
            inner.seq = op.seq;
            inner.last_at = op.at;
        }
        if let Some(at) = last_at(&pool).await? {
            inner.last_at = at;
        }
        tracing::info!(
            seq = inner.seq,
            snapshot = snapshot_seq,
            replayed = ops.len(),
            "op log loaded"
        );

        let log = Self {
            pool,
            inner: Arc::new(Mutex::new(inner)),
            tx: broadcast::channel(256).0,
            snapshot_every,
        };
        let mut inner = log.inner.lock().await;
        if inner.seq - inner.snapshot_seq >= log.snapshot_every {
            log.write_snapshot(&mut inner).await?;
        }
        drop(inner);
        Ok(log)
    }

    /// Current state and the sequence number it reflects.
    pub async fn snapshot(&self) -> (i64, State) {
        let inner = self.inner.lock().await;
        (inner.seq, inner.state.clone())
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<LoggedOp> {
        self.tx.subscribe()
    }

    /// Ops with `seq > since`, oldest first.
    pub async fn since(&self, since: i64, limit: i64) -> Result<Vec<LoggedOp>, sqlx::Error> {
        fetch_since(&self.pool, since, limit).await
    }

    /// Validates, persists and broadcasts an op. Resubmitting a known
    /// `op_id` returns the original entry without applying it again.
    pub async fn submit(&self, envelope: Envelope) -> Result<LoggedOp, SubmitError> {
        let mut inner = self.inner.lock().await;
        if let Some(existing) = fetch_by_op_id(&self.pool, envelope.op_id).await? {
            return Ok(existing);
        }
        let at = now().max(inner.last_at);
        let mut next = inner.state.clone();
        next.apply(&envelope.op, at)?;

        let payload =
            serde_json::to_string(&envelope.op).map_err(|e| sqlx::Error::Encode(e.into()))?;
        let seq: i64 = sqlx::query(
            "INSERT INTO ops (op_id, at, v, payload) VALUES (?, ?, ?, ?) RETURNING seq",
        )
        .bind(envelope.op_id.0.to_string())
        .bind(at.0)
        .bind(OP_VERSION)
        .bind(payload)
        .fetch_one(&self.pool)
        .await?
        .try_get("seq")?;

        inner.state = next;
        inner.seq = seq;
        inner.last_at = at;
        if inner.seq - inner.snapshot_seq >= self.snapshot_every {
            // A failed snapshot only costs replay time at the next start.
            if let Err(e) = self.write_snapshot(&mut inner).await {
                tracing::warn!(error = %e, "writing snapshot");
            }
        }
        drop(inner);

        let logged = LoggedOp { seq, at, envelope };
        // No receivers is fine.
        let _ = self.tx.send(logged.clone());
        Ok(logged)
    }

    async fn write_snapshot(&self, inner: &mut Inner) -> Result<(), sqlx::Error> {
        let state =
            serde_json::to_string(&inner.state).map_err(|e| sqlx::Error::Encode(e.into()))?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT OR REPLACE INTO snapshots (seq, v, state) VALUES (?, ?, ?)")
            .bind(inner.seq)
            .bind(STATE_VERSION)
            .bind(state)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM snapshots WHERE seq < ?")
            .bind(inner.seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        inner.snapshot_seq = inner.seq;
        tracing::info!(seq = inner.seq, "snapshot written");
        Ok(())
    }
}

/// Latest snapshot in the current state format, if any.
async fn load_snapshot(pool: &SqlitePool) -> anyhow::Result<Option<(State, i64)>> {
    let row = sqlx::query("SELECT seq, state FROM snapshots WHERE v = ? ORDER BY seq DESC LIMIT 1")
        .bind(STATE_VERSION)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let seq: i64 = row.try_get("seq")?;
    let json: String = row.try_get("state")?;
    match serde_json::from_str(&json) {
        Ok(state) => Ok(Some((state, seq))),
        Err(e) => {
            tracing::warn!(error = %e, seq, "ignoring unreadable snapshot");
            Ok(None)
        }
    }
}

async fn last_at(pool: &SqlitePool) -> Result<Option<Timestamp>, sqlx::Error> {
    let at: Option<i64> = sqlx::query("SELECT MAX(at) AS at FROM ops")
        .fetch_one(pool)
        .await?
        .try_get("at")?;
    Ok(at.map(Timestamp))
}

fn decode(row: &SqliteRow) -> Result<LoggedOp, sqlx::Error> {
    let op_id: String = row.try_get("op_id")?;
    let v: u32 = row.try_get("v")?;
    let payload: String = row.try_get("payload")?;
    let json = serde_json::from_str(&payload).map_err(decode_err)?;
    Ok(LoggedOp {
        seq: row.try_get("seq")?,
        at: Timestamp(row.try_get("at")?),
        envelope: Envelope {
            v: OP_VERSION,
            op_id: OpId(op_id.parse().map_err(decode_err)?),
            op: hol_core::schema::decode_op(v, json).map_err(decode_err)?,
        },
    })
}

async fn fetch_since(
    pool: &SqlitePool,
    since: i64,
    limit: i64,
) -> Result<Vec<LoggedOp>, sqlx::Error> {
    sqlx::query("SELECT seq, op_id, at, v, payload FROM ops WHERE seq > ? ORDER BY seq LIMIT ?")
        .bind(since)
        .bind(limit)
        .fetch_all(pool)
        .await?
        .iter()
        .map(decode)
        .collect()
}

async fn fetch_by_op_id(pool: &SqlitePool, op_id: OpId) -> Result<Option<LoggedOp>, sqlx::Error> {
    sqlx::query("SELECT seq, op_id, at, v, payload FROM ops WHERE op_id = ?")
        .bind(op_id.0.to_string())
        .fetch_optional(pool)
        .await?
        .as_ref()
        .map(decode)
        .transpose()
}
