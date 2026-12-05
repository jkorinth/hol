// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTTP and `WebSocket` API, mounted under `/api/v1`.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hol_core::{Envelope, OpId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::log::{Log, LoggedOp, SubmitError};

const MAX_PAGE: i64 = 1000;

pub fn router(log: Log) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/state", get(state))
        .route("/api/v1/ops", get(ops_since).post(submit))
        .route("/api/v1/ws", get(ws))
        .with_state(log)
}

#[derive(Serialize)]
struct Snapshot {
    seq: i64,
    state: hol_core::State,
}

async fn state(State(log): State<Log>) -> Json<Snapshot> {
    let (seq, state) = log.snapshot().await;
    Json(Snapshot { seq, state })
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    since: i64,
}

async fn ops_since(State(log): State<Log>, Query(q): Query<Since>) -> Response {
    match log.since(q.since, MAX_PAGE).await {
        Ok(ops) => Json(ops).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "reading op log");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Outcome for one submitted op. Ops are processed in order; a rejected op
/// does not stop the ones after it.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(untagged)]
pub enum SubmitResult {
    Accepted {
        op_id: OpId,
        seq: i64,
    },
    /// `op_id` is missing if the op could not be decoded at all.
    Rejected {
        op_id: Option<OpId>,
        error: String,
    },
}

async fn submit(State(log): State<Log>, Json(batch): Json<Vec<Value>>) -> Response {
    let mut results = Vec::with_capacity(batch.len());
    for json in batch {
        let raw_op_id = json
            .get("op_id")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok());
        let envelope = match Envelope::decode(json) {
            Ok(envelope) => envelope,
            Err(e) => {
                results.push(SubmitResult::Rejected {
                    op_id: raw_op_id,
                    error: e.to_string(),
                });
                continue;
            }
        };
        let op_id = envelope.op_id;
        if let Err(e) = envelope.op.validate() {
            results.push(SubmitResult::Rejected {
                op_id: Some(op_id),
                error: e.to_string(),
            });
            continue;
        }
        match log.submit(envelope).await {
            Ok(LoggedOp { seq, .. }) => results.push(SubmitResult::Accepted { op_id, seq }),
            Err(SubmitError::Rejected(e)) => {
                results.push(SubmitResult::Rejected {
                    op_id: Some(op_id),
                    error: e.to_string(),
                });
            }
            Err(SubmitError::Storage(e)) => {
                tracing::error!(error = %e, "writing op log");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    }
    Json(results).into_response()
}

/// Pushes every accepted op as a JSON text message. If a client falls
/// behind, the socket is closed; it reconnects and catches up via
/// `GET /api/v1/ops?since=`.
async fn ws(State(log): State<Log>, upgrade: WebSocketUpgrade) -> Response {
    // Subscribe before the handshake completes so no op is missed.
    let rx = log.subscribe();
    upgrade.on_upgrade(move |socket| feed(socket, rx))
}

async fn feed(mut socket: WebSocket, mut rx: broadcast::Receiver<LoggedOp>) {
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(op) => {
                    let Ok(text) = serde_json::to_string(&op) else { break };
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_) | RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}
