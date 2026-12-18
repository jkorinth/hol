// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTTP calls to the hol server. The session cookie is sent automatically
//! because the UI is served from the same origin.

use gloo_net::http::{Request, Response};
use hol_core::{Compat, Envelope, ImageId, OpId, State};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Not logged in, or the session was revoked.
    Unauthorized,
    /// The server answered with an error message.
    Server(String),
    /// The server could not be reached.
    Network,
    /// The requested thing does not exist.
    NotFound,
    /// The server speaks another protocol major; `newer` if it is ahead.
    Incompatible { newer: bool },
}

impl ApiError {
    /// The text for errors without a server message of their own.
    pub fn text(&self) -> String {
        let t = crate::i18n::texts();
        match self {
            Self::Server(m) => m.clone(),
            Self::Network => t.offline.into(),
            Self::Incompatible { newer: true } => t.update_reload.into(),
            Self::Incompatible { newer: false } => t.server_outdated.into(),
            Self::Unauthorized | Self::NotFound => "?".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct User {
    pub name: String,
}

#[derive(Deserialize)]
pub struct Snapshot {
    pub seq: i64,
    pub state: State,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum SubmitResult {
    Accepted {
        #[allow(dead_code)]
        seq: i64,
    },
    Rejected {
        op_id: Option<OpId>,
        error: String,
    },
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

async fn check(res: Result<Response, gloo_net::Error>) -> Result<Response, ApiError> {
    let res = res.map_err(|_| ApiError::Network)?;
    let server = res.headers().get(hol_core::PROTOCOL_HEADER);
    if let Compat::Incompatible { newer } = hol_core::compat(server.as_deref()) {
        return Err(ApiError::Incompatible { newer });
    }
    match res.status() {
        200..=299 => Ok(res),
        401 => Err(ApiError::Unauthorized),
        404 => Err(ApiError::NotFound),
        _ => Err(ApiError::Server(
            res.json::<ErrorBody>()
                .await
                .map_or_else(|_| format!("HTTP {}", res.status()), |b| b.error),
        )),
    }
}

async fn json<T: for<'de> Deserialize<'de>>(res: Response) -> Result<T, ApiError> {
    res.json()
        .await
        .map_err(|e| ApiError::Server(e.to_string()))
}

pub async fn me() -> Result<User, ApiError> {
    json(check(Request::get("/api/v1/me").send().await).await?).await
}

#[derive(Serialize)]
struct Login<'a> {
    username: &'a str,
    password: &'a str,
    device: &'a str,
}

pub async fn login(username: &str, password: &str, device: &str) -> Result<(), ApiError> {
    let req = Request::post("/api/v1/login")
        .json(&Login {
            username,
            password,
            device,
        })
        .map_err(|_| ApiError::Network)?;
    check(req.send().await).await.map(|_| ())
}

pub async fn logout() -> Result<(), ApiError> {
    check(Request::post("/api/v1/logout").send().await)
        .await
        .map(|_| ())
}

pub async fn state() -> Result<Snapshot, ApiError> {
    json(check(Request::get("/api/v1/state").send().await).await?).await
}

/// Raw JSON, so the replica can skip ops of a newer protocol minor.
pub async fn ops_since(seq: i64) -> Result<Vec<serde_json::Value>, ApiError> {
    let url = format!("/api/v1/ops?since={seq}");
    json(check(Request::get(&url).send().await).await?).await
}

#[derive(Deserialize)]
struct Uploaded {
    id: ImageId,
}

/// Uploads a photo; the server stores a cleaned, scaled copy.
pub async fn upload_image(file: web_sys::File) -> Result<ImageId, ApiError> {
    let req = Request::post("/api/v1/images")
        .header("content-type", &file.type_())
        .body(file)
        .map_err(|_| ApiError::Network)?;
    let up: Uploaded = json(check(req.send().await).await?).await?;
    Ok(up.id)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Product {
    pub barcode: String,
    pub name: Option<String>,
    pub brand: Option<String>,
    pub quantity: Option<String>,
    pub image: bool,
}

/// Looks up a barcode in the product database, via the server.
pub async fn lookup(barcode: &str, lang: &str) -> Result<Option<Product>, ApiError> {
    let url = format!("/api/v1/lookup/{barcode}?lang={lang}");
    match check(Request::get(&url).send().await).await {
        Ok(res) => json(res).await.map(Some),
        Err(ApiError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Stores the product database's image for `barcode` as an item image.
pub async fn import_image(barcode: &str, lang: &str) -> Result<ImageId, ApiError> {
    let url = format!("/api/v1/lookup/{barcode}/image?lang={lang}");
    let up: Uploaded = json(check(Request::post(&url).send().await).await?).await?;
    Ok(up.id)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Candidate {
    pub token: String,
    /// Same image across responses, for dropping duplicates.
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SourceStatus {
    pub id: String,
    pub source: String,
    /// `ok`, `busy` or `failed`.
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SearchResult {
    pub candidates: Vec<Candidate>,
    pub sources: Vec<SourceStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Imported {
    pub id: ImageId,
    pub barcode: Option<String>,
    pub details: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Source {
    /// E.g. "Wikimedia Commons".
    #[serde(rename = "source")]
    pub name: String,
    pub author: Option<String>,
    pub license: Option<String>,
    #[serde(default)]
    pub license_url: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub restrictions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CreditEntry {
    pub image: ImageId,
    pub item: String,
    #[serde(flatten)]
    pub source: Source,
}

/// A signed-in device of the current user.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Device {
    pub id: String,
    /// Name the device gave when signing in.
    #[serde(rename = "device")]
    pub name: String,
    pub last_used_at: i64,
    /// The device making the request.
    pub current: bool,
}

pub async fn devices() -> Result<Vec<Device>, ApiError> {
    json(check(Request::get("/api/v1/devices").send().await).await?).await
}

pub async fn revoke_device(id: &str) -> Result<(), ApiError> {
    check(
        Request::delete(&format!("/api/v1/devices/{}", encode(id)))
            .send()
            .await,
    )
    .await
    .map(|_| ())
}

#[derive(Serialize)]
struct PasswordChange<'a> {
    current: &'a str,
    new: &'a str,
}

/// Changes the password; the server signs out all other devices.
pub async fn change_password(current: &str, new: &str) -> Result<(), ApiError> {
    let req = Request::post("/api/v1/password")
        .json(&PasswordChange { current, new })
        .map_err(|_| ApiError::Network)?;
    check(req.send().await).await.map(|_| ())
}

/// Attribution for all imported images in use.
pub async fn image_credits() -> Result<Vec<CreditEntry>, ApiError> {
    json(check(Request::get("/api/v1/image-credits").send().await).await?).await
}

fn encode(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}

/// Searches images in the product database and on Wikimedia, via the
/// server.
/// `source` is an [`ImageSource`] id.
pub async fn search_images(
    query: &str,
    lang: &str,
    source: &str,
) -> Result<SearchResult, ApiError> {
    let url = format!(
        "/api/v1/image-search?q={}&lang={lang}&source={source}",
        encode(query)
    );
    json(check(Request::get(&url).send().await).await?).await
}

/// An image source enabled on the server, in display order.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ImageSource {
    pub id: String,
    pub name: String,
}

pub async fn image_sources() -> Result<Vec<ImageSource>, ApiError> {
    json(check(Request::get("/api/v1/image-sources").send().await).await?).await
}

pub fn source_icon_url(id: &str) -> String {
    format!("/api/v1/image-sources/{}/icon", encode(id))
}

pub fn candidate_thumb_url(token: &str) -> String {
    format!("/api/v1/image-search/{}/thumb", encode(token))
}

pub async fn import_candidate(token: &str, lang: &str) -> Result<Imported, ApiError> {
    let url = format!("/api/v1/image-search/{}?lang={lang}", encode(token));
    json(check(Request::post(&url).send().await).await?).await
}

/// Attribution of an imported image; `None` for own photos.
pub async fn image_source(id: ImageId) -> Result<Option<Source>, ApiError> {
    let url = format!("/api/v1/images/{id}/source");
    json(check(Request::get(&url).send().await).await?).await
}

/// URL of a stored image.
pub fn image_url(id: ImageId) -> String {
    format!("/api/v1/images/{id}")
}

pub async fn submit(ops: &[Envelope]) -> Result<Vec<SubmitResult>, ApiError> {
    let req = Request::post("/api/v1/ops")
        .json(ops)
        .map_err(|_| ApiError::Network)?;
    json(check(req.send().await).await?).await
}
