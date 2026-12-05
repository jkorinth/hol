// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTTP and `WebSocket` API, mounted under `/api/v1`.
//!
//! Everything except `/healthz` and `/api/v1/login` needs a device token,
//! sent as `Authorization: Bearer <token>` or as the `hol_token` cookie.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hol_core::{Envelope, OpId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::auth::{Auth, AuthError, User};
use crate::log::{Log, LoggedOp, SubmitError};

const MAX_PAGE: i64 = 1000;
const COOKIE_NAME: &str = "hol_token";
/// 400 days, the maximum browsers accept.
const COOKIE_MAX_AGE: u64 = 400 * 24 * 60 * 60;

/// Shared server state.
#[derive(Clone)]
pub struct App {
    pub log: Log,
    pub auth: Auth,
    /// Mark the session cookie `Secure` (HTTPS only).
    pub secure_cookies: bool,
}

impl App {
    #[must_use]
    pub fn new(log: Log, secure_cookies: bool) -> Self {
        let auth = Auth::new(log.pool().clone());
        Self {
            log,
            auth,
            secure_cookies,
        }
    }
}

/// The token used for the current request.
#[derive(Clone)]
struct Token(String);

pub fn router(app: App) -> Router {
    let protected = Router::new()
        .route("/api/v1/me", get(me))
        .route("/api/v1/logout", post(logout))
        .route("/api/v1/state", get(state))
        .route("/api/v1/ops", get(ops_since).post(submit))
        .route("/api/v1/ws", get(ws))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_auth));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/login", post(login))
        .merge(protected)
        .with_state(app)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn internal(e: &dyn std::fmt::Display) -> Response {
    tracing::error!(error = %e, "request failed");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
}

fn request_token(headers: &HeaderMap) -> Option<String> {
    if let Some(bearer) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        return Some(bearer.trim().to_owned());
    }
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE_NAME)
        .map(|(_, v)| v.to_owned())
}

async fn require_auth(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let Some(token) = request_token(req.headers()) else {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    match app.auth.authenticate(&token).await {
        Ok(Some(user)) => {
            req.extensions_mut().insert(user);
            req.extensions_mut().insert(Token(token));
            next.run(req).await
        }
        Ok(None) => error(StatusCode::UNAUTHORIZED, "unauthorized"),
        Err(e) => internal(&e),
    }
}

fn session_cookie(value: &str, max_age: u64, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static(""))
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
    #[serde(default)]
    device: String,
}

#[derive(Serialize)]
struct LoginResponse {
    token: String,
    user: User,
}

async fn login(State(app): State<App>, Json(req): Json<LoginRequest>) -> Response {
    match app
        .auth
        .login(&req.username, &req.password, &req.device)
        .await
    {
        Ok((user, token)) => {
            let cookie = session_cookie(&token, COOKIE_MAX_AGE, app.secure_cookies);
            let mut res = Json(LoginResponse { token, user }).into_response();
            res.headers_mut().insert(SET_COOKIE, cookie);
            res
        }
        Err(AuthError::InvalidCredentials) => {
            error(StatusCode::UNAUTHORIZED, "invalid user name or password")
        }
        Err(AuthError::RateLimited) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "too many failed attempts, try again later",
        ),
        Err(e) => internal(&e),
    }
}

async fn logout(State(app): State<App>, Extension(Token(token)): Extension<Token>) -> Response {
    if let Err(e) = app.auth.revoke(&token).await {
        return internal(&e);
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert(SET_COOKIE, session_cookie("", 0, app.secure_cookies));
    res
}

async fn me(Extension(user): Extension<User>) -> Json<User> {
    Json(user)
}

#[derive(Serialize)]
struct Snapshot {
    seq: i64,
    state: hol_core::State,
}

async fn state(State(app): State<App>) -> Json<Snapshot> {
    let (seq, state) = app.log.snapshot().await;
    Json(Snapshot { seq, state })
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    since: i64,
}

async fn ops_since(State(app): State<App>, Query(q): Query<Since>) -> Response {
    match app.log.since(q.since, MAX_PAGE).await {
        Ok(ops) => Json(ops).into_response(),
        Err(e) => internal(&e),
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

async fn submit(State(app): State<App>, Json(batch): Json<Vec<Value>>) -> Response {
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
        match app.log.submit(envelope).await {
            Ok(LoggedOp { seq, .. }) => results.push(SubmitResult::Accepted { op_id, seq }),
            Err(SubmitError::Rejected(e)) => {
                results.push(SubmitResult::Rejected {
                    op_id: Some(op_id),
                    error: e.to_string(),
                });
            }
            Err(SubmitError::Storage(e)) => return internal(&e),
        }
    }
    Json(results).into_response()
}

/// Pushes every accepted op as a JSON text message. If a client falls
/// behind, the socket is closed; it reconnects and catches up via
/// `GET /api/v1/ops?since=`.
async fn ws(State(app): State<App>, upgrade: WebSocketUpgrade) -> Response {
    // Subscribe before the handshake completes so no op is missed.
    let rx = app.log.subscribe();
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
