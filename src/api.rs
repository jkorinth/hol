// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTTP and `WebSocket` API, mounted under `/api/v1`.
//!
//! Everything except `/healthz` and `/api/v1/login` needs a device token,
//! sent as `Authorization: Bearer <token>` or as the session cookie
//! (`__Host-hol_token` over HTTPS, `hol_token` otherwise).

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use bytes::Bytes;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, REFERRER_POLICY,
    RETRY_AFTER, SET_COOKIE, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use hol_core::{Envelope, OpId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tower::ServiceBuilder;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use uuid::Uuid;

use crate::auth::{Auth, AuthError, Device, User};
use crate::fetch::FetchError;
use crate::image_search::{ImageSearch, SearchError, Sources};
use crate::images::{ImageError, Images, MAX_UPLOAD};
use crate::limits::{self, ClientIp, Connections, Kind, RateLimiter};
use crate::log::{Log, LoggedOp, SubmitError};
use crate::lookup::{Lookup, LookupError};
use crate::wikimedia::Wikimedia;

const MAX_PAGE: i64 = 1000;
/// Ops per `POST /api/v1/ops`; clients send more in several batches.
pub const MAX_BATCH: usize = 500;
/// `WebSocket`s per device, e.g. several tabs.
const MAX_SOCKETS: usize = 8;
/// Longest a request may take; image searches wait up to 20 s for a source.
const REQUEST_TIMEOUT: Duration = Duration::from_mins(1);
/// The session cookie. Over HTTPS with the `__Host-` prefix, which browsers
/// accept only from this host, so other subdomains cannot plant one.
const COOKIE_NAME: &str = "hol_token";
const COOKIE_NAME_HTTPS: &str = "__Host-hol_token";
/// 400 days, the maximum browsers accept.
const COOKIE_MAX_AGE: u64 = 400 * 24 * 60 * 60;

/// Shared server state.
#[derive(Clone)]
pub struct App {
    pub log: Log,
    pub auth: Auth,
    pub images: Images,
    /// Product lookup by barcode; `None` when disabled.
    pub lookup: Option<Lookup>,
    pub wikimedia: Option<Wikimedia>,
    pub image_search: ImageSearch,
    /// Clients use HTTPS: `Secure` cookies and HSTS.
    pub https: bool,
    /// Directory with the built web UI, served at `/`.
    pub web_dir: Option<PathBuf>,
    /// Reverse proxies whose `X-Forwarded-For` is believed.
    pub trusted_proxies: Arc<[IpAddr]>,
    pub limiter: RateLimiter,
    sockets: Connections<Uuid>,
}

impl App {
    #[must_use]
    pub fn new(log: Log, images: Images, https: bool) -> Self {
        let auth = Auth::new(log.pool().clone());
        Self {
            log,
            auth,
            images,
            lookup: None,
            wikimedia: None,
            image_search: ImageSearch::new(None, None),
            https,
            web_dir: None,
            trusted_proxies: Arc::from([]),
            limiter: RateLimiter::default(),
            sockets: Connections::default(),
        }
    }

    /// Enables product lookup by barcode.
    #[must_use]
    pub fn with_lookup(mut self, lookup: Lookup) -> Self {
        self.lookup = Some(lookup);
        self.image_search = ImageSearch::new(self.lookup.clone(), self.wikimedia.clone());
        self
    }

    /// Enables image search on Wikipedia and Wikimedia Commons.
    #[must_use]
    pub fn with_wikimedia(mut self, wikimedia: Wikimedia) -> Self {
        self.wikimedia = Some(wikimedia);
        self.image_search = ImageSearch::new(self.lookup.clone(), self.wikimedia.clone());
        self
    }

    /// Believes `X-Forwarded-For` from these reverse proxies.
    #[must_use]
    pub fn with_trusted_proxies(mut self, proxies: &[IpAddr]) -> Self {
        self.trusted_proxies = Arc::from(proxies);
        self
    }

    /// Serves the web UI from `dir`.
    #[must_use]
    pub fn with_web_dir(mut self, dir: PathBuf) -> Self {
        self.web_dir = Some(dir);
        self
    }
}

/// The token used for the current request.
#[derive(Clone)]
struct Token(String);

/// The device (token) ID of the current request.
#[derive(Clone, Copy)]
struct DeviceId(Uuid);

/// One year; tells browsers to use only HTTPS for this host.
const HSTS: HeaderValue = HeaderValue::from_static("max-age=31536000");

pub fn router(app: App) -> Router {
    let protected = Router::new()
        .route("/api/v1/me", get(me))
        .route("/api/v1/logout", post(logout))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/devices/{id}", delete(revoke_device))
        .route("/api/v1/password", post(change_password))
        .route("/api/v1/state", get(state))
        .route("/api/v1/ops", get(ops_since).post(submit))
        .route("/api/v1/ws", get(ws))
        .route(
            "/api/v1/images",
            post(upload_image).layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .route("/api/v1/images/{id}", get(image))
        .route("/api/v1/lookup/{barcode}", get(lookup))
        .route("/api/v1/lookup/{barcode}/image", post(import_image))
        .route("/api/v1/images/{id}/source", get(image_source))
        .route("/api/v1/image-credits", get(image_credits))
        .route("/api/v1/image-search", get(search_images))
        .route("/api/v1/image-sources", get(image_sources))
        .route("/api/v1/image-sources/{id}/icon", get(source_icon))
        .route("/api/v1/image-search/{token}", post(import_candidate))
        .route("/api/v1/image-search/{token}/thumb", get(candidate_thumb))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_auth));
    let https = app.https;
    let web_dir = app.web_dir.clone();
    let api = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/login", post(login))
        .merge(protected)
        .route(
            "/api/{*rest}",
            axum::routing::any(|| async { error(StatusCode::NOT_FOUND, "not found") }),
        )
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .route_layer(middleware::from_fn_with_state(app.clone(), limit))
        .with_state(app)
        .layer(SetResponseHeaderLayer::if_not_present(
            CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));
    let router = match web_dir {
        Some(dir) => {
            let index = ServeFile::new(dir.join("index.html"));
            api.fallback_service(
                ServiceBuilder::new()
                    .layer(SetResponseHeaderLayer::overriding(
                        CACHE_CONTROL,
                        HeaderValue::from_static("no-cache"),
                    ))
                    .service(ServeDir::new(dir).precompressed_gzip().fallback(index)),
            )
        }
        None => api,
    };
    router.layer(middleware::map_response(move |res| async move {
        harden(res, https)
    }))
}

/// Restricts what a browser may do with our responses. The web UI loads
/// nothing from other origins and needs no inline script or style.
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self'; img-src 'self' data: blob:; connect-src 'self'; \
    manifest-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

fn harden(mut res: Response, https: bool) -> Response {
    let h = res.headers_mut();
    h.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(self), geolocation=(), microphone=()"),
    );
    if https {
        h.insert(STRICT_TRANSPORT_SECURITY, HSTS);
    }
    // On every response, errors included, so clients notice a server update
    // on whatever request comes first.
    if let Ok(v) = HeaderValue::from_str(&hol_core::protocol()) {
        h.insert(hol_core::PROTOCOL_HEADER, v);
    }
    res
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn internal(e: &dyn std::fmt::Display) -> Response {
    tracing::error!(error = %e, "request failed");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
}

/// Resolves the client's address and applies the rate limits.
async fn limit(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let ip = limits::client_ip(limits::peer(&req), req.headers(), &app.trusted_proxies);
    req.extensions_mut().insert(ClientIp(ip));
    let kind = if req.uri().path() == "/api/v1/login" || req.uri().path() == "/api/v1/password" {
        Kind::Login
    } else {
        Kind::Api
    };
    if let Err(wait) = app.limiter.check(kind, ip) {
        tracing::warn!(%ip, ?kind, "rate limited");
        let mut res = error(StatusCode::TOO_MANY_REQUESTS, "too many requests");
        if let Ok(v) = HeaderValue::from_str(&wait.as_secs().max(1).to_string()) {
            res.headers_mut().insert(RETRY_AFTER, v);
        }
        return res;
    }
    next.run(req).await
}

fn cookie_name(https: bool) -> &'static str {
    if https {
        COOKIE_NAME_HTTPS
    } else {
        COOKIE_NAME
    }
}

fn request_token(headers: &HeaderMap, https: bool) -> Option<String> {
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
        .find(|(k, _)| *k == cookie_name(https))
        .map(|(_, v)| v.to_owned())
}

async fn require_auth(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let Some(token) = request_token(req.headers(), app.https) else {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    match app.auth.authenticate(&token).await {
        Ok(Some((user, device))) => {
            req.extensions_mut().insert(user);
            req.extensions_mut().insert(Token(token));
            req.extensions_mut().insert(DeviceId(device));
            next.run(req).await
        }
        Ok(None) => error(StatusCode::UNAUTHORIZED, "unauthorized"),
        Err(e) => internal(&e),
    }
}

fn session_cookie(value: &str, max_age: u64, secure: bool) -> HeaderValue {
    let name = cookie_name(secure);
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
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

async fn login(
    State(app): State<App>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(req): Json<LoginRequest>,
) -> Response {
    match app
        .auth
        .login_from(&req.username, &req.password, &req.device, ip)
        .await
    {
        Ok((user, token)) => {
            tracing::info!(user = user.name, %ip, device = req.device, "signed in");
            let cookie = session_cookie(&token, COOKIE_MAX_AGE, app.https);
            let mut res = Json(LoginResponse { token, user }).into_response();
            res.headers_mut().insert(SET_COOKIE, cookie);
            res
        }
        Err(e) => {
            if matches!(e, AuthError::InvalidCredentials | AuthError::RateLimited) {
                let user: String = req.username.chars().take(64).collect();
                tracing::warn!(user, %ip, error = %e, "sign-in failed");
            }
            auth_error(&e)
        }
    }
}

fn auth_error(e: &AuthError) -> Response {
    match e {
        AuthError::InvalidCredentials => {
            error(StatusCode::UNAUTHORIZED, "invalid user name or password")
        }
        AuthError::RateLimited => error(
            StatusCode::TOO_MANY_REQUESTS,
            "too many failed attempts, try again later",
        ),
        AuthError::Busy => error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()),
        AuthError::WeakPassword => error(StatusCode::BAD_REQUEST, &e.to_string()),
        e => internal(e),
    }
}

#[derive(Deserialize)]
struct PasswordRequest {
    current: String,
    new: String,
}

/// Changes the password; signs out all other devices.
async fn change_password(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Json(req): Json<PasswordRequest>,
) -> Response {
    match app
        .auth
        .change_password(&user, &req.current, &req.new, device, ip)
        .await
    {
        Ok(()) => {
            tracing::info!(user = user.name, %ip, "password changed");
            StatusCode::NO_CONTENT.into_response()
        }
        // The current password was wrong: not a reason to sign out.
        Err(AuthError::InvalidCredentials) => {
            error(StatusCode::FORBIDDEN, "the current password is wrong")
        }
        Err(e) => auth_error(&e),
    }
}

async fn logout(State(app): State<App>, Extension(Token(token)): Extension<Token>) -> Response {
    if let Err(e) = app.auth.revoke(&token).await {
        return internal(&e);
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert(SET_COOKIE, session_cookie("", 0, app.https));
    res
}

fn image_error(e: ImageError) -> Response {
    match e {
        ImageError::Io(e) => internal(&e),
        e @ ImageError::TooLarge => error(StatusCode::PAYLOAD_TOO_LARGE, &e.to_string()),
        e => error(StatusCode::UNSUPPORTED_MEDIA_TYPE, &e.to_string()),
    }
}

fn lookup_error(e: &LookupError) -> Response {
    match e {
        LookupError::InvalidBarcode => error(StatusCode::BAD_REQUEST, &e.to_string()),
        LookupError::Fetch(FetchError::RateLimited(_)) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "product database busy, try again later",
        ),
        LookupError::Fetch(_) | LookupError::Invalid => {
            tracing::warn!(error = %e, "product lookup failed");
            error(StatusCode::BAD_GATEWAY, "product database not reachable")
        }
    }
}

#[derive(Deserialize)]
struct Lang {
    #[serde(default)]
    lang: String,
}

async fn lookup(
    State(app): State<App>,
    Path(barcode): Path<String>,
    Query(q): Query<Lang>,
) -> Response {
    let Some(lookup) = &app.lookup else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "product lookup is disabled",
        );
    };
    match lookup.product(&barcode, &q.lang).await {
        Ok(Some((product, _))) => Json(product).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "product not found"),
        Err(e) => lookup_error(&e),
    }
}

/// Imports the product's image as a new item image.
async fn import_image(
    State(app): State<App>,
    Path(barcode): Path<String>,
    Query(q): Query<Lang>,
) -> Response {
    let Some(lookup) = &app.lookup else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "product lookup is disabled",
        );
    };
    let url = match lookup.product(&barcode, &q.lang).await {
        Ok(Some((_, Some(url)))) => url,
        Ok(_) => return error(StatusCode::NOT_FOUND, "no product image"),
        Err(e) => return lookup_error(&e),
    };
    let bytes = match lookup.image(url).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return error(StatusCode::NOT_FOUND, "no product image"),
        Err(e) => return lookup_error(&e),
    };
    match app
        .images
        .store_with_source(bytes, Some(lookup.source(&barcode)))
        .await
    {
        Ok(id) => (StatusCode::CREATED, Json(json!({ "id": id }))).into_response(),
        Err(e) => image_error(e),
    }
}

fn search_error(e: SearchError) -> Response {
    match e {
        SearchError::InvalidQuery => error(StatusCode::BAD_REQUEST, &e.to_string()),
        SearchError::UnknownToken | SearchError::UnknownSource | SearchError::NoIcon => {
            error(StatusCode::NOT_FOUND, &e.to_string())
        }
        SearchError::Upstream => error(StatusCode::BAD_GATEWAY, &e.to_string()),
        SearchError::Image(e) => image_error(e),
    }
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    lang: String,
    /// `wikipedia`, `products`, `commons`, `wikimedia` (both Wikimedia
    /// sources) or absent for all.
    source: Option<Sources>,
}

async fn search_images(State(app): State<App>, Query(q): Query<SearchQuery>) -> Response {
    if !app.image_search.is_enabled() {
        return error(StatusCode::SERVICE_UNAVAILABLE, "image search is disabled");
    }
    let which = q.source.unwrap_or(Sources::All);
    match app.image_search.search_in(&q.q, &q.lang, which).await {
        Ok(result) => Json(result).into_response(),
        Err(e) => search_error(e),
    }
}

async fn image_sources(State(app): State<App>) -> Response {
    Json(app.image_search.sources()).into_response()
}

async fn source_icon(State(app): State<App>, Path(id): Path<String>) -> Response {
    match app.image_search.icon(&id).await {
        Ok(png) => (
            [
                (CONTENT_TYPE, HeaderValue::from_static("image/png")),
                (
                    CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=86400"),
                ),
            ],
            png,
        )
            .into_response(),
        Err(e) => search_error(e),
    }
}

async fn candidate_thumb(State(app): State<App>, Path(token): Path<Uuid>) -> Response {
    match app.image_search.thumb(token).await {
        Ok(jpeg) => (
            [
                (CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
                (
                    CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=900"),
                ),
            ],
            jpeg,
        )
            .into_response(),
        Err(e) => search_error(e),
    }
}

async fn import_candidate(
    State(app): State<App>,
    Path(token): Path<Uuid>,
    Query(q): Query<Lang>,
) -> Response {
    match app.image_search.import(token, &q.lang, &app.images).await {
        Ok(imported) => (StatusCode::CREATED, Json(imported)).into_response(),
        Err(e) => search_error(e),
    }
}

async fn image_source(State(app): State<App>, Path(id): Path<Uuid>) -> Response {
    match app.images.source(hol_core::ImageId(id)).await {
        // `null` for own photos, which need no attribution.
        Ok(source) => Json(source).into_response(),
        Err(e) => internal(&e),
    }
}

#[derive(Serialize)]
struct Credit {
    image: hol_core::ImageId,
    item: String,
    #[serde(flatten)]
    source: crate::images::Source,
}

/// Attribution for every imported image currently used by an item.
async fn image_credits(State(app): State<App>) -> Response {
    let (_, state) = app.log.snapshot().await;
    let mut items: Vec<_> = state
        .items
        .values()
        .filter_map(|i| i.image.map(|img| (img, i.name.clone())))
        .collect();
    items.sort_by_cached_key(|a| a.1.to_lowercase());
    let mut credits = Vec::new();
    for (image, item) in items {
        match app.images.source(image).await {
            Ok(Some(source)) => credits.push(Credit {
                image,
                item,
                source,
            }),
            Ok(None) => {}
            Err(e) => return internal(&e),
        }
    }
    Json(credits).into_response()
}

async fn upload_image(State(app): State<App>, body: bytes::Bytes) -> Response {
    match app.images.store(body).await {
        Ok(id) => (StatusCode::CREATED, Json(json!({ "id": id }))).into_response(),
        Err(e) => image_error(e),
    }
}

async fn image(State(app): State<App>, Path(id): Path<Uuid>) -> Response {
    match app.images.load(hol_core::ImageId(id)).await {
        Ok(Some(jpeg)) => (
            [
                (CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
                // Images never change; a new picture gets a new ID.
                (
                    CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=31536000, immutable"),
                ),
            ],
            jpeg,
        )
            .into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "image not found"),
        Err(e) => internal(&e),
    }
}

async fn me(Extension(user): Extension<User>) -> Json<User> {
    Json(user)
}

#[derive(Serialize)]
struct DeviceInfo {
    #[serde(flatten)]
    device: Device,
    /// The device making this request.
    current: bool,
}

async fn devices(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Extension(DeviceId(current)): Extension<DeviceId>,
) -> Response {
    match app.auth.devices(user.id).await {
        Ok(devices) => Json(
            devices
                .into_iter()
                .map(|device| DeviceInfo {
                    current: device.id == current,
                    device,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => internal(&e),
    }
}

async fn revoke_device(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(id): Path<Uuid>,
) -> Response {
    match app.auth.revoke_device(user.id, id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "device not found"),
        Err(e) => internal(&e),
    }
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
    if batch.len() > MAX_BATCH {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            &format!("at most {MAX_BATCH} ops per request"),
        );
    }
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
async fn ws(
    State(app): State<App>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(slot) = app.sockets.acquire(device, MAX_SOCKETS) else {
        return error(StatusCode::TOO_MANY_REQUESTS, "too many connections");
    };
    // Subscribe before the handshake completes so no op is missed.
    let rx = app.log.subscribe();
    // Clients send nothing but pings and closes.
    upgrade
        .max_message_size(4096)
        .on_upgrade(move |socket| async move {
            feed(socket, rx).await;
            drop(slot);
        })
}

/// Pings idle connections, so dead ones are noticed and closed.
const PING_EVERY: Duration = Duration::from_secs(30);

async fn feed(mut socket: WebSocket, mut rx: broadcast::Receiver<LoggedOp>) {
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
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
