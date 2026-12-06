// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTTP calls to the hol server. The session cookie is sent automatically
//! because the UI is served from the same origin.

use gloo_net::http::{Request, Response};
use hol_core::{Envelope, ImageId, LoggedOp, OpId, State};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Not logged in, or the session was revoked.
    Unauthorized,
    /// The server answered with an error message.
    Server(String),
    /// The server could not be reached.
    Network,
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
    match res.status() {
        200..=299 => Ok(res),
        401 => Err(ApiError::Unauthorized),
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

pub async fn ops_since(seq: i64) -> Result<Vec<LoggedOp>, ApiError> {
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
