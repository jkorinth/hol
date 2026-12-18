// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

// Test scenarios and mock servers read best top to bottom.
#![allow(clippy::too_many_lines)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::StreamExt;
use hol::images::Images;
use hol::{App, Log, LoggedOp, api};
use hol_core::{EntryId, EntryOp, Envelope, ItemId, ItemOp, ListId, ListOp, Op, OpId};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

const USER: &str = "alice";
const PASSWORD: &str = "correct horse battery";

fn temp_images() -> Images {
    Images::open(std::env::temp_dir().join(format!("hol-images-{}", OpId::new()))).unwrap()
}

struct TestApp {
    router: axum::Router,
    log: Log,
    token: String,
}

/// An in-memory server with one user, logged in.
async fn test_app() -> TestApp {
    let log = Log::in_memory().await.unwrap();
    let app = App::new(log.clone(), temp_images(), false);
    app.auth.add_user(USER, PASSWORD).await.unwrap();
    let (_, token) = app.auth.login(USER, PASSWORD, "test").await.unwrap();
    TestApp {
        router: api::router(app),
        log,
        token,
    }
}

impl TestApp {
    async fn call(&self, mut req: Request<Body>) -> (StatusCode, Value) {
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {}", self.token).parse().unwrap(),
        );
        send(&self.router, req).await
    }
}

async fn send(router: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn post_json(uri: &str, body: &Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_ops(ops: &[Envelope]) -> Request<Body> {
    Request::post("/api/v1/ops")
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(ops).unwrap()))
        .unwrap()
}

fn env(op: impl Into<Op>) -> Envelope {
    Envelope::new(op)
}

#[tokio::test]
async fn submit_replay_and_idempotency() {
    let app = test_app().await;

    let list = ListId::new();
    let item = ItemId::new();
    let entry = EntryId::new();
    let create = env(ListOp::Create {
        id: list,
        name: "Weekly".into(),
    });
    let batch = vec![
        create.clone(),
        env(ItemOp::Create {
            id: item,
            name: "Milk".into(),
            category: None,
        }),
        env(EntryOp::Add {
            id: entry,
            list,
            item,
            quantity: None,
            note: String::new(),
        }),
        env(EntryOp::Check { id: EntryId::new() }), // unknown entry
        env(EntryOp::Check { id: entry }),
    ];
    let (status, body) = app.call(post_ops(&batch)).await;
    assert_eq!(status, StatusCode::OK);
    let results = body.as_array().unwrap();
    assert_eq!(results.len(), 5);
    assert_eq!(results[0]["seq"], 1);
    assert!(results[3]["error"].as_str().unwrap().contains("not found"));
    assert_eq!(results[4]["seq"], 4);

    // Resubmitting a known op_id is a no-op that returns the original seq.
    let (_, body) = app.call(post_ops(&[create])).await;
    assert_eq!(body[0]["seq"], 1);

    let (_, body) = app.call(get("/api/v1/state")).await;
    assert_eq!(body["seq"], 4);
    assert!(body["state"]["entries"][entry.to_string()]["checked_at"].is_i64());

    let (_, body) = app.call(get("/api/v1/ops?since=2")).await;
    let ops: Vec<LoggedOp> = serde_json::from_value(body).unwrap();
    assert_eq!(ops.iter().map(|o| o.seq).collect::<Vec<_>>(), vec![3, 4]);
}

#[tokio::test]
async fn state_survives_restart() {
    let dir = std::env::temp_dir().join(format!("hol-test-{}", OpId::new()));
    let db = dir.join("hol.db");
    let list = ListId::new();
    {
        let log = Log::open(&db).await.unwrap();
        log.submit(env(ListOp::Create {
            id: list,
            name: "Weekly".into(),
        }))
        .await
        .unwrap();
        log.submit(env(ListOp::Rename {
            id: list,
            name: "Groceries".into(),
        }))
        .await
        .unwrap();
    }
    let log = Log::open(&db).await.unwrap();
    let (seq, state) = log.snapshot().await;
    assert_eq!(seq, 2);
    assert_eq!(state.lists[&list].name, "Groceries");
    drop(log);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn websocket_pushes_accepted_ops() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let app = test_app().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, app.router.clone()).into_future());

    let url = format!("ws://{addr}/api/v1/ws");
    assert!(
        tokio_tungstenite::connect_async(url.as_str())
            .await
            .is_err()
    );

    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", app.token).parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let list = ListId::new();
    app.log
        .submit(env(ListOp::Create {
            id: list,
            name: "Weekly".into(),
        }))
        .await
        .unwrap();

    let msg = ws.next().await.unwrap().unwrap();
    let op: LoggedOp = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(op.seq, 1);
    assert_eq!(
        op.envelope.op,
        ListOp::Create {
            id: list,
            name: "Weekly".into()
        }
        .into()
    );
}

#[tokio::test]
async fn snapshot_then_replay_tail() {
    let dir = std::env::temp_dir().join(format!("hol-test-{}", OpId::new()));
    let db = dir.join("hol.db");
    let list = ListId::new();
    {
        let log = Log::open_with(&db, 3).await.unwrap();
        log.submit(env(ListOp::Create {
            id: list,
            name: "n0".into(),
        }))
        .await
        .unwrap();
        for n in 1..5 {
            log.submit(env(ListOp::Rename {
                id: list,
                name: format!("n{n}"),
            }))
            .await
            .unwrap();
        }
    }
    // Snapshot at seq 3, ops 4 and 5 replayed on top.
    let log = Log::open_with(&db, 3).await.unwrap();
    let (seq, state) = log.snapshot().await;
    assert_eq!(seq, 5);
    assert_eq!(state.lists[&list].name, "n4");
    drop(log);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn undecodable_ops_are_rejected_individually() {
    let app = test_app().await;
    let good = env(ListOp::Create {
        id: ListId::new(),
        name: "Weekly".into(),
    });
    let op_id = OpId::new();
    let batch = serde_json::json!([
        {"op_id": op_id, "entity": "list", "type": "explode"},
        {"v": 99, "op_id": OpId::new(), "entity": "list"},
        good,
    ]);
    let (status, body) = app.call(post_json("/api/v1/ops", &batch)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body[0]["op_id"], op_id.to_string());
    assert!(body[0]["error"].is_string());
    assert!(body[1]["error"].as_str().unwrap().contains("version"));
    assert_eq!(body[2]["seq"], 1);
}

#[tokio::test]
async fn invalid_ops_are_rejected() {
    let app = test_app().await;
    let op = env(ListOp::Create {
        id: ListId::new(),
        name: "x".repeat(hol_core::validate::MAX_NAME + 1),
    });
    let (_, body) = app.call(post_ops(&[op])).await;
    assert!(body[0]["error"].as_str().unwrap().contains("at most"));
}

#[tokio::test]
async fn requests_without_valid_token_are_rejected() {
    let app = test_app().await;
    for uri in ["/api/v1/state", "/api/v1/ops", "/api/v1/me"] {
        let (status, _) = send(&app.router, get(uri)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let req = Request::get("/api/v1/state")
        .header("authorization", "Bearer hol_forged")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app.router, req).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(send(&app.router, get("/healthz")).await.0, StatusCode::OK);
}

#[tokio::test]
async fn login_cookie_and_logout() {
    let app = test_app().await;
    let creds =
        serde_json::json!({"username": USER, "password": "wrong password", "device": "web"});
    let (status, _) = send(&app.router, post_json("/api/v1/login", &creds)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let creds = serde_json::json!({"username": USER, "password": PASSWORD, "device": "web"});
    let res = app
        .router
        .clone()
        .oneshot(post_json("/api/v1/login", &creds))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = res.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let session = cookie.split(';').next().unwrap().to_owned();

    let with_cookie = |req: Request<Body>| {
        let (mut parts, body) = req.into_parts();
        parts.headers.insert("cookie", session.parse().unwrap());
        Request::from_parts(parts, body)
    };
    let (status, body) = send(&app.router, with_cookie(get("/api/v1/me"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["name"], USER);

    let logout = Request::post("/api/v1/logout").body(Body::empty()).unwrap();
    let (status, _) = send(&app.router, with_cookie(logout)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&app.router, with_cookie(get("/api/v1/me"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn devices_list_and_revoke() {
    let app = test_app().await;
    let (status, body) = app.call(get("/api/v1/devices")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["current"], true);
    assert_eq!(body[0]["device"], "test");

    let id = body[0]["id"].as_str().unwrap();
    let req = Request::delete(format!("/api/v1/devices/{id}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.call(req).await.0, StatusCode::NO_CONTENT);
    assert_eq!(
        app.call(get("/api/v1/me")).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn hsts_only_with_https() {
    for https in [false, true] {
        let router = api::router(App::new(
            Log::in_memory().await.unwrap(),
            temp_images(),
            https,
        ));
        let res = router.oneshot(get("/healthz")).await.unwrap();
        assert_eq!(
            res.headers().contains_key("strict-transport-security"),
            https
        );
    }
}

#[tokio::test]
async fn every_response_names_the_protocol() {
    let router = api::router(App::new(
        Log::in_memory().await.unwrap(),
        temp_images(),
        true,
    ));
    for uri in ["/healthz", "/api/v1/me"] {
        let res = router.clone().oneshot(get(uri)).await.unwrap();
        assert_eq!(
            res.headers()[hol_core::PROTOCOL_HEADER],
            hol_core::protocol().as_str(),
            "{uri}"
        );
    }
}

#[tokio::test]
async fn serves_web_ui_with_security_headers() {
    let dir = std::env::temp_dir().join(format!("hol-web-{}", OpId::new()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.html"), "<!doctype html><title>hol</title>").unwrap();
    std::fs::write(dir.join("app.js"), "export {};").unwrap();
    let app =
        App::new(Log::in_memory().await.unwrap(), temp_images(), true).with_web_dir(dir.clone());
    let router = api::router(app);

    for (uri, expect) in [
        ("/", "<title>"),
        ("/lists/123", "<title>"),
        ("/app.js", "export"),
    ] {
        let res = router.clone().oneshot(get(uri)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        let h = res.headers();
        assert!(
            h["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("default-src 'none'")
        );
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert_eq!(h["cache-control"], "no-cache");
        assert!(h.contains_key("strict-transport-security"));
        let body = res.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains(expect), "{uri}");
    }

    let res = router.clone().oneshot(get("/api/v1/nope")).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.headers()["cache-control"], "no-store");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn image_upload_and_download() {
    let app = test_app().await;
    let mut png = Vec::new();
    image::RgbImage::from_pixel(2000, 1000, image::Rgb([1, 2, 3]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();

    let upload = |body: Vec<u8>| {
        Request::post("/api/v1/images")
            .header("content-type", "image/png")
            .body(Body::from(body))
            .unwrap()
    };
    let (status, body) = app.call(upload(png.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = body["id"].as_str().unwrap().to_owned();

    // Without a token: no image.
    let (status, _) = send(&app.router, get(&format!("/api/v1/images/{id}"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let mut req = get(&format!("/api/v1/images/{id}"));
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", app.token).parse().unwrap(),
    );
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "image/jpeg");
    assert!(
        res.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!((img.width(), img.height()), (1024, 512));

    let (status, _) = app.call(upload(b"<svg/>".to_vec())).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (status, _) = app
        .call(get(&format!("/api/v1/images/{}", OpId::new())))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A stand-in for Open Food Facts on a local port.
async fn mock_off() -> String {
    use axum::routing::get;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let img_url = format!("{base}/img/front.png");
    let redirect_url = format!("{base}/img/redirect");
    let mut png = Vec::new();
    image::RgbImage::from_pixel(40, 30, image::Rgb([9, 9, 9]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let router = axum::Router::new()
        .route(
            "/api/v2/product/{code}",
            get(
                move |axum::extract::Path(code): axum::extract::Path<String>| {
                    let img_url = img_url.clone();
                    let redirect_url = redirect_url.clone();
                    async move {
                        let product = match code.as_str() {
                            "4000000000017" => serde_json::json!({
                                "product_name": "Whole milk",
                                "product_name_de": "Vollmilch",
                                "brands": "Testhof, Other",
                                "quantity": "1 l",
                                "image_front_url": img_url,
                            }),
                            "4000000000024" => serde_json::json!({
                                "product_name": "Evil",
                                "image_front_url": "https://169.254.169.254/latest/meta-data",
                            }),
                            "4000000000031" => serde_json::json!({
                                "product_name": "Redirect",
                                "image_front_url": redirect_url,
                            }),
                            _ => return axum::Json(serde_json::json!({"status": 0})),
                        };
                        axum::Json(serde_json::json!({"status": 1, "product": product}))
                    }
                },
            ),
        )
        .route("/img/front.png", get(move || async move { png.clone() }))
        .route(
            "/img/redirect",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [("location", "http://127.0.0.1:1/secret")],
                )
            }),
        );
    tokio::spawn(axum::serve(listener, router).into_future());
    base
}

#[tokio::test]
async fn barcode_lookup_and_image_import() {
    let base = mock_off().await;
    let mut app = test_app().await;
    let log = app.log.clone();
    let state = App::new(log, temp_images(), false)
        .with_lookup(hol::lookup::Lookup::new(&base, None).unwrap());
    state.auth.add_user("carol", PASSWORD).await.unwrap();
    let (_, token) = state.auth.login("carol", PASSWORD, "test").await.unwrap();
    app.router = api::router(state);
    app.token = token;

    let (status, body) = app.call(get("/api/v1/lookup/4000000000017?lang=de")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["name"], "Vollmilch");
    assert_eq!(body["brand"], "Testhof");
    assert_eq!(body["quantity"], "1 l");
    assert_eq!(body["image"], true);

    let (status, body) = app
        .call(
            Request::post("/api/v1/lookup/4000000000017/image")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(body["id"].is_string());

    // Image URLs outside the allowlist are never fetched.
    let (_, body) = app.call(get("/api/v1/lookup/4000000000024")).await;
    assert_eq!(body["image"], false);
    // Redirects are not followed.
    let (status, _) = app
        .call(
            Request::post("/api/v1/lookup/4000000000031/image")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);

    let (status, _) = app.call(get("/api/v1/lookup/4000000000048")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.call(get("/api/v1/lookup/123")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn lookup_disabled() {
    let app = test_app().await;
    let (status, _) = app.call(get("/api/v1/lookup/4000000000017")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// Stand-ins for Open Food Facts search and the Wikipedia/Commons APIs.
async fn mock_sources() -> String {
    use axum::extract::Query;
    use axum::routing::get;
    use std::collections::HashMap;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let img = format!("{base}/img/front.png");
    let mut png = Vec::new();
    image::RgbImage::from_pixel(640, 480, image::Rgb([90, 160, 60]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();

    let mut ico = Vec::new();
    image::RgbaImage::from_pixel(48, 48, image::Rgba([20, 20, 20, 255]))
        .write_to(&mut std::io::Cursor::new(&mut ico), image::ImageFormat::Ico)
        .unwrap();
    let icon = move || {
        let ico = ico.clone();
        async move { ico }
    };

    let (i1, i2, i3) = (img.clone(), img.clone(), img.clone());
    let router = axum::Router::new()
        .route("/favicon.ico", get(icon.clone()))
        .route("/en/static/favicon/wikipedia.ico", get(icon.clone()))
        .route("/commons/static/favicon/commons.ico", get(icon.clone()))
        .route("/wikidata/static/favicon/wikidata.ico", get(icon))
        .route(
            "/wikidata/w/api.php",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let claim = |file: &str, rank: &str| {
                    serde_json::json!({"rank": rank,
                        "mainsnak": {"datavalue": {"value": file, "type": "string"}}})
                };
                match (q.get("action").map(String::as_str), q.get("entity").map(String::as_str)) {
                    (Some("wbsearchentities"), _) => {
                        assert_eq!(q.get("language").map(String::as_str), Some("de"));
                        axum::Json(serde_json::json!({"search": [
                            {"id": "Q1", "label": "Pastinake", "description": "Gemüsepflanze"},
                            {"id": "Q2", "label": "Pastinakenbauer"},
                            {"id": "Q3", "label": "Pastinakenweg"},
                        ]}))
                    }
                    // The preferred image wins; deprecated ones never do.
                    (Some("wbgetclaims"), Some("Q1")) => axum::Json(serde_json::json!({"claims": {"P18": [
                        claim("Old parsnip.jpg", "deprecated"),
                        claim("Parsnip field.jpg", "normal"),
                        claim("Pastinaca sativa.jpg", "preferred"),
                    ]}})),
                    (Some("wbgetclaims"), Some("Q2")) => axum::Json(serde_json::json!({"claims": {"P18": [
                        claim("Bauer.jpg", "normal"),
                    ]}})),
                    _ => axum::Json(serde_json::json!({"claims": {}})),
                }
            }),
        )
        .route(
            "/error/de/w/api.php",
            get(|| async {
                axum::Json(serde_json::json!({"error": {
                    "code": "badvalue", "info": "Unrecognized value for parameter"}}))
            }),
        )
        .route(
            "/api/v2/product/{code}",
            get(move || {
                let img = i1.clone();
                async move {
                    axum::Json(serde_json::json!({"status": 1, "product": {
                        "product_name": "Whole milk", "product_name_de": "Vollmilch",
                        "brands": "Testhof", "quantity": "1 l", "image_front_url": img,
                    }}))
                }
            }),
        )
        .route(
            "/cgi/search.pl",
            get(move || {
                let img = i2.clone();
                async move {
                    axum::Json(serde_json::json!({"products": [
                        {"code": "4000000000017", "product_name_de": "Vollmilch",
                         "brands": "Testhof", "quantity": "1 l", "image_front_small_url": img},
                        {"code": "4000000000024", "product_name": "No image"},
                        {"code": "x", "product_name": "Bad code", "image_front_small_url": img},
                    ]}))
                }
            }),
        )
        .route(
            "/de/w/api.php",
            get(move |Query(q): Query<HashMap<String, String>>| {
                let img = i3.clone();
                async move {
                    if q.get("prop").is_some_and(|p| p.contains("pageimages")) {
                        axum::Json(serde_json::json!({"query": {"pages": [
                            {"title": "Pastinake", "index": 1, "pageimage": "Pastinake.jpg",
                             "thumbnail": {"source": img},
                             "langlinks": [{"lang": "en", "title": "Parsnip"}]},
                            {"title": "No image", "index": 2},
                            {"title": "Pastinakenbauer", "index": 3, "pageimage": "Bauer.jpg",
                             "thumbnail": {"source": img}},
                        ]}}))
                    } else {
                        axum::Json(serde_json::json!({"query": {"pages": [
                            {"title": "File:Pastinake.jpg", "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "descriptionurl": "https://commons.wikimedia.org/wiki/File:Pastinake.jpg",
                                "extmetadata": {
                                    "Artist": {"value": "<a href=\"//x\">jdoe</a>"},
                                    "Attribution": {"value": "Photo: Jane Doe"},
                                    "License": {"value": "cc-by-sa-4.0"},
                                    "LicenseShortName": {"value": "CC BY-SA 4.0"},
                                    "LicenseUrl": {"value": "https://creativecommons.org/licenses/by-sa/4.0"},
                                },
                            }]},
                            // A person: personality rights.
                            {"title": "File:Bauer.jpg", "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "extmetadata": {
                                    "License": {"value": "cc-by-4.0"},
                                    "Restrictions": {"value": "personality"},
                                },
                            }]},
                        ]}}))
                    }
                }
            }),
        )
        .route(
            "/commons/w/api.php",
            get({
                let img = img.clone();
                move |Query(q): Query<HashMap<String, String>>| {
                    let img = img.clone();
                    async move {
                        // Images of Wikidata items, looked up by title.
                        if let Some(titles) = q.get("titles") {
                            let pages: Vec<_> = titles.split('|').map(|t| {
                                let license = if t.contains("Bauer") { "personality" } else { "" };
                                serde_json::json!({"title": t, "imageinfo": [{
                                    "thumburl": img, "mime": "image/jpeg",
                                    "extmetadata": {
                                        "Artist": {"value": "Jo Gardener"},
                                        "License": {"value": "cc-by-sa-4.0"},
                                        "LicenseShortName": {"value": "CC BY-SA 4.0"},
                                        "Restrictions": {"value": license},
                                    }}]})
                            }).collect();
                            return axum::Json(serde_json::json!({"query": {"pages": pages}}));
                        }
                        // Found only with the English term from the langlinks.
                        if q.get("gsrsearch").is_some_and(|s| s.starts_with("Parsnip")) {
                            return axum::Json(serde_json::json!({"query": {"pages": [
                                {"title": "File:Parsnips.jpg", "index": 1, "imageinfo": [{
                                    "thumburl": img, "mime": "image/jpeg",
                                    "extmetadata": {"License": {"value": "cc0"}}}]},
                            ]}}));
                        }
                        let free = serde_json::json!({"License": {"value": "cc0"}});
                        axum::Json(serde_json::json!({"query": {"pages": [
                            {"title": "File:Pastinaken_Markt.jpg", "index": 1, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "extmetadata": {"License": {"value": "cc-by-sa-3.0"},
                                                "Restrictions": {"value": "trademarked"}}}]},
                            {"title": "File:Pastinake.svg", "index": 2, "imageinfo": [{
                                "thumburl": img, "mime": "image/svg+xml", "extmetadata": free}]},
                            {"title": "File:Evil.jpg", "index": 3, "imageinfo": [{
                                "thumburl": "https://169.254.169.254/x.jpg",
                                "mime": "image/jpeg", "extmetadata": free}]},
                            {"title": "File:Gfdl.jpg", "index": 4, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "extmetadata": {"License": {"value": "gfdl"}}}]},
                            {"title": "File:Nc.jpg", "index": 5, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "extmetadata": {"License": {"value": "cc-by-nc-2.0"}}}]},
                            {"title": "File:Bad.jpg", "index": 6, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg", "badfile": true,
                                "extmetadata": free}]},
                            {"title": "File:Nazi.jpg", "index": 7, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg",
                                "extmetadata": {"License": {"value": "pd"},
                                                "Restrictions": {"value": "nazi"}}}]},
                            {"title": "File:Unknown.jpg", "index": 8, "imageinfo": [{
                                "thumburl": img, "mime": "image/jpeg"}]},
                        ]}}))
                    }
                }
            }),
        )
        .route("/img/front.png", get(move || async move { png.clone() }))
        .route(
            "/forbidden/de/w/api.php",
            get(|| async { (StatusCode::FORBIDDEN, "Please comply with the User-Agent policy") }),
        )
        .route(
            "/busy/w/api.php",
            get(|| async { (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "120")], "slow down") }),
        );
    tokio::spawn(axum::serve(listener, router).into_future());
    base
}

#[tokio::test]
async fn image_search_reports_each_source() {
    let base = mock_sources().await;
    let search = hol::image_search::ImageSearch::new(
        None,
        Some(
            hol::wikimedia::Wikimedia::new(
                &format!("{base}/forbidden/{{lang}}"),
                &format!("{base}/busy/"),
                Some("admin@example.org"),
            )
            .unwrap(),
        ),
    );
    let result = search.search("Pastinake", "de").await.unwrap();
    assert!(result.candidates.is_empty());
    let st: Vec<_> = result
        .sources
        .iter()
        .map(|s| (s.source, s.status))
        .collect();
    assert_eq!(
        st,
        [
            ("Wikipedia", hol::image_search::Status::Failed),
            ("Wikimedia Commons", hol::image_search::Status::Busy),
            ("OpenMoji", hol::image_search::Status::Ok)
        ]
    );
    // The reason is kept for logs and diagnostics.
    assert!(
        result.sources[0]
            .error
            .as_deref()
            .unwrap()
            .contains("HTTP 403 Please comply with the User-Agent policy")
    );
    // After a 429, the source is left alone until Retry-After has passed.
    let again = search.search("Pastinake", "de").await.unwrap();
    assert_eq!(again.sources[1].status, hol::image_search::Status::Busy);
}

#[tokio::test]
async fn wikidata_and_openmoji() {
    let base = mock_sources().await;
    let mut app = test_app().await;
    let state = App::new(app.log.clone(), temp_images(), false).with_wikimedia(
        hol::wikimedia::Wikimedia::new(
            &format!("{base}/{{lang}}"),
            &format!("{base}/commons/"),
            Some("admin@example.org"),
        )
        .unwrap()
        .with_wikidata(&format!("{base}/wikidata"))
        .unwrap(),
    );
    state.auth.add_user("dave", PASSWORD).await.unwrap();
    let (_, token) = state.auth.login("dave", PASSWORD, "test").await.unwrap();
    app.router = api::router(state);
    app.token = token;

    let (_, sources) = app.call(get("/api/v1/image-sources")).await;
    let ids: Vec<_> = sources
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["wikidata", "wikipedia", "commons", "openmoji"]);

    let (status, body) = app
        .call(get(
            "/api/v1/image-search?q=Pastinake&lang=de&source=wikidata",
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Q2's image shows a person, Q3 has none.
    let c = body["candidates"].as_array().unwrap();
    assert_eq!(c.len(), 1, "{body}");
    assert_eq!(c[0]["title"], "Pastinake");
    assert_eq!(c[0]["subtitle"], "Gemüsepflanze");
    assert_eq!(c[0]["key"], "File:Pastinaca sativa.jpg");
    let (status, body) = app
        .call(
            Request::post(format!(
                "/api/v1/image-search/{}?lang=de",
                c[0]["token"].as_str().unwrap()
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (_, source) = app
        .call(get(&format!(
            "/api/v1/images/{}/source",
            body["id"].as_str().unwrap()
        )))
        .await;
    assert_eq!(source["source"], "Wikimedia Commons");
    assert_eq!(source["author"], "Jo Gardener");

    // Bundled graphics, found by German words.
    let (_, body) = app
        .call(get(
            "/api/v1/image-search?q=M%C3%B6hren&lang=de&source=openmoji",
        ))
        .await;
    let c = body["candidates"].as_array().unwrap();
    assert_eq!(c[0]["title"], "Karotte");
    assert_eq!(c[0]["source"], "OpenMoji");
    let (status, body) = app
        .call(
            Request::post(format!(
                "/api/v1/image-search/{}?lang=de",
                c[0]["token"].as_str().unwrap()
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (_, source) = app
        .call(get(&format!(
            "/api/v1/images/{}/source",
            body["id"].as_str().unwrap()
        )))
        .await;
    assert_eq!(source["source"], "OpenMoji");
    assert_eq!(source["license"], "CC BY-SA 4.0");
    assert!(source["author"].as_str().unwrap().ends_with("/ OpenMoji"));
    assert_eq!(source["url"], "https://openmoji.org/library/emoji-1F955/");

    for id in ["wikidata", "openmoji"] {
        let mut req = get(&format!("/api/v1/image-sources/{id}/icon"));
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {}", app.token).parse().unwrap(),
        );
        let res = app.router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{id}");
    }
}

#[tokio::test]
async fn mediawiki_errors_are_reported() {
    let base = mock_sources().await;
    let search = hol::image_search::ImageSearch::new(
        None,
        Some(
            hol::wikimedia::Wikimedia::new(
                &format!("{base}/error/{{lang}}"),
                &format!("{base}/missing/"),
                Some("admin@example.org"),
            )
            .unwrap(),
        ),
    );
    let result = search.search("Pastinake", "de").await.unwrap();
    let errors: Vec<_> = result
        .sources
        .iter()
        .map(|s| (s.status, s.error.clone().unwrap_or_default()))
        .collect();
    assert_eq!(errors[0].0, hol::image_search::Status::Failed);
    assert!(
        errors[0].1.contains("badvalue: Unrecognized value"),
        "{errors:?}"
    );
    assert_eq!(errors[1].0, hol::image_search::Status::Failed);
    assert!(errors[1].1.contains("API not found (404)"), "{errors:?}");
}

#[tokio::test]
async fn image_search_thumbs_import_and_attribution() {
    let base = mock_sources().await;
    let mut app = test_app().await;
    let state = App::new(app.log.clone(), temp_images(), false)
        .with_lookup(hol::lookup::Lookup::new(&base, None).unwrap())
        .with_wikimedia(
            hol::wikimedia::Wikimedia::new(
                &format!("{base}/{{lang}}"),
                &format!("{base}/commons/"),
                Some("admin@example.org"),
            )
            .unwrap(),
        );
    state.auth.add_user("carol", PASSWORD).await.unwrap();
    let (_, token) = state.auth.login("carol", PASSWORD, "test").await.unwrap();
    app.router = api::router(state);
    app.token = token;

    let (status, body) = app
        .call(get("/api/v1/image-search?q=Pastinake&lang=de"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let c = body["candidates"].as_array().unwrap();
    let summary: Vec<(String, String)> = c
        .iter()
        .map(|c| {
            (
                c["source"].as_str().unwrap().to_owned(),
                c["title"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("Wikipedia".into(), "Pastinake".into()),
            ("Open Food Facts".into(), "Vollmilch".into()),
            ("Wikimedia Commons".into(), "Parsnips".into()),
            ("Wikimedia Commons".into(), "Pastinaken Markt".into()),
        ]
    );
    assert_eq!(c[1]["subtitle"], "Testhof · 1 l");
    let statuses: Vec<_> = body["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["source"].as_str().unwrap(), s["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        statuses,
        [
            ("Wikipedia", "ok"),
            ("Open Food Facts", "ok"),
            ("Wikimedia Commons", "ok"),
            ("OpenMoji", "ok")
        ]
    );

    // Sources can be asked separately.
    for (source, expected) in [
        ("products", vec!["Open Food Facts"]),
        ("wikimedia", vec!["Wikipedia", "Wikimedia Commons"]),
        ("wikipedia", vec!["Wikipedia"]),
        ("commons", vec!["Wikimedia Commons"]),
    ] {
        let (_, body) = app
            .call(get(&format!(
                "/api/v1/image-search?q=Pastinake&lang=de&source={source}"
            )))
            .await;
        let names: Vec<_> = body["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["source"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, expected);
        if source == "commons" {
            // Still searched with the English article title.
            assert_eq!(body["candidates"][0]["title"], "Parsnips");
        }
    }

    // Enabled sources with their icons, re-encoded as small PNGs.
    let (_, sources) = app.call(get("/api/v1/image-sources")).await;
    let ids: Vec<_> = sources
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["wikipedia", "products", "commons", "openmoji"]);
    for id in ids {
        let mut req = get(&format!("/api/v1/image-sources/{id}/icon"));
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {}", app.token).parse().unwrap(),
        );
        let res = app.router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{id}");
        assert_eq!(res.headers()["content-type"], "image/png");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (32, 32));
    }
    let (status, _) = app.call(get("/api/v1/image-sources/evil/icon")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for candidate in c {
        let token = candidate["token"].as_str().unwrap();
        let mut req = get(&format!("/api/v1/image-search/{token}/thumb"));
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {}", app.token).parse().unwrap(),
        );
        let res = app.router.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let img = image::load_from_memory(&bytes).unwrap();
        assert!(img.width() <= 256 && img.height() <= 256);
    }

    let import = |token: &str| {
        Request::post(format!("/api/v1/image-search/{token}?lang=de"))
            .body(Body::empty())
            .unwrap()
    };
    let (status, body) = app.call(import(c[0]["token"].as_str().unwrap())).await;
    assert_eq!(status, StatusCode::CREATED);
    let wiki_image: hol_core::ImageId = serde_json::from_value(body["id"].clone()).unwrap();
    let (_, source) = app
        .call(get(&format!(
            "/api/v1/images/{}/source",
            body["id"].as_str().unwrap()
        )))
        .await;
    assert_eq!(source["source"], "Wikimedia Commons");
    // The attribution the author asks for wins over the user name.
    assert_eq!(source["author"], "Photo: Jane Doe");
    assert_eq!(source["license"], "CC BY-SA 4.0");
    assert_eq!(
        source["license_url"],
        "https://creativecommons.org/licenses/by-sa/4.0"
    );

    let (status, body) = app.call(import(c[1]["token"].as_str().unwrap())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["barcode"], "4000000000017");
    assert_eq!(body["details"], "Testhof · 1 l");
    let (_, source) = app
        .call(get(&format!(
            "/api/v1/images/{}/source",
            body["id"].as_str().unwrap()
        )))
        .await;
    assert_eq!(source["source"], "Open Food Facts");
    assert_eq!(source["author"], "Open Food Facts contributors");
    assert_eq!(source["license"], "CC BY-SA 3.0");

    // Imported images are credited while an item uses them.
    let (_, credits) = app.call(get("/api/v1/image-credits")).await;
    assert_eq!(credits.as_array().unwrap().len(), 0);
    let item = ItemId::new();
    app.call(post_ops(&[
        env(ItemOp::Create {
            id: item,
            name: "Pastinake".into(),
            category: None,
        }),
        env(ItemOp::SetImage {
            id: item,
            image: Some(wiki_image),
        }),
    ]))
    .await;
    let (_, credits) = app.call(get("/api/v1/image-credits")).await;
    assert_eq!(credits[0]["item"], "Pastinake");
    assert_eq!(credits[0]["author"], "Photo: Jane Doe");

    let (status, _) = app.call(import(&OpId::new().to_string())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.call(get("/api/v1/image-search?q=%20")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

fn from(ip: &str, mut req: Request<Body>) -> Request<Body> {
    let addr: std::net::SocketAddr = format!("{ip}:40000").parse().unwrap();
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(addr));
    req
}

#[tokio::test]
async fn login_is_rate_limited_per_client() {
    let log = Log::in_memory().await.unwrap();
    let app =
        App::new(log, temp_images(), false).with_trusted_proxies(&["127.0.0.1".parse().unwrap()]);
    let router = api::router(app);
    // Different names, so the lockout per name does not kick in first.
    let wrong = |i: usize| serde_json::json!({"username": format!("user{i}"), "password": "wrong password", "device": "x"});
    for i in 0..10 {
        let (status, _) = send(
            &router,
            from("203.0.113.1", post_json("/api/v1/login", &wrong(i))),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let res = router
        .clone()
        .oneshot(from("203.0.113.1", post_json("/api/v1/login", &wrong(99))))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(res.headers().contains_key("retry-after"));

    // Another client is not affected, also behind the trusted proxy.
    let mut req = from("127.0.0.1", post_json("/api/v1/login", &wrong(99)));
    req.headers_mut().insert(
        "x-forwarded-for",
        "203.0.113.1, 198.51.100.2".parse().unwrap(),
    );
    let (status, _) = send(&router, req).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A client cannot pretend to be another one without the proxy.
    let mut req = from("203.0.113.1", post_json("/api/v1/login", &wrong(99)));
    req.headers_mut()
        .insert("x-forwarded-for", "198.51.100.3".parse().unwrap());
    let (status, _) = send(&router, req).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn change_password_over_the_api() {
    let app = test_app().await;
    let (status, _) = app
        .call(post_json(
            "/api/v1/password",
            &serde_json::json!({"current": "wrong password", "new": "a new long password"}),
        ))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = app
        .call(post_json(
            "/api/v1/password",
            &serde_json::json!({"current": PASSWORD, "new": "short"}),
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = app
        .call(post_json(
            "/api/v1/password",
            &serde_json::json!({"current": PASSWORD, "new": "a new long password"}),
        ))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // This device stays signed in.
    let (status, _) = app.call(get("/api/v1/me")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn large_batches_are_refused() {
    let app = test_app().await;
    let ops: Vec<Envelope> = (0..=api::MAX_BATCH)
        .map(|i| {
            env(ListOp::Create {
                id: ListId::new(),
                name: format!("List {i}"),
            })
        })
        .collect();
    let (status, _) = app.call(post_ops(&ops)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn https_uses_host_only_cookie() {
    let log = Log::in_memory().await.unwrap();
    let app = App::new(log, temp_images(), true);
    app.auth.add_user(USER, PASSWORD).await.unwrap();
    let router = api::router(app);
    let creds = serde_json::json!({"username": USER, "password": PASSWORD, "device": "x"});
    let res = router
        .clone()
        .oneshot(post_json("/api/v1/login", &creds))
        .await
        .unwrap();
    let cookie = res.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(cookie.starts_with("__Host-hol_token=hol_"), "{cookie}");
    assert!(cookie.contains("; Secure"));
    let token = cookie
        .split(';')
        .next()
        .unwrap()
        .split_once('=')
        .unwrap()
        .1
        .to_owned();
    // Only the prefixed cookie counts.
    let mut req = get("/api/v1/me");
    req.headers_mut()
        .insert("cookie", format!("hol_token={token}").parse().unwrap());
    assert_eq!(send(&router, req).await.0, StatusCode::UNAUTHORIZED);
    let mut req = get("/api/v1/me");
    req.headers_mut().insert(
        "cookie",
        format!("__Host-hol_token={token}").parse().unwrap(),
    );
    assert_eq!(send(&router, req).await.0, StatusCode::OK);
}
