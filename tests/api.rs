// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::StreamExt;
use hol::{Log, LoggedOp, api};
use hol_core::{EntryId, EntryOp, Envelope, ItemId, ItemOp, ListId, ListOp, Op, OpId};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn post_ops(ops: &[Envelope]) -> Request<Body> {
    Request::post("/api/v1/ops")
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(ops).unwrap()))
        .unwrap()
}

fn env(op: impl Into<Op>) -> Envelope {
    Envelope {
        op_id: OpId::new(),
        op: op.into(),
    }
}

#[tokio::test]
async fn submit_replay_and_idempotency() {
    let log = Log::in_memory().await.unwrap();
    let app = api::router(log);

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
    let (status, body) = call(&app, post_ops(&batch)).await;
    assert_eq!(status, StatusCode::OK);
    let results = body.as_array().unwrap();
    assert_eq!(results.len(), 5);
    assert_eq!(results[0]["seq"], 1);
    assert!(results[3]["error"].as_str().unwrap().contains("not found"));
    assert_eq!(results[4]["seq"], 4);

    // Resubmitting a known op_id is a no-op that returns the original seq.
    let (_, body) = call(&app, post_ops(&[create])).await;
    assert_eq!(body[0]["seq"], 1);

    let (_, body) = call(
        &app,
        Request::get("/api/v1/state").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(body["seq"], 4);
    assert!(body["state"]["entries"][entry.to_string()]["checked_at"].is_i64());

    let (_, body) = call(
        &app,
        Request::get("/api/v1/ops?since=2")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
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
    let log = Log::in_memory().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, api::router(log.clone())).into_future());

    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws"))
        .await
        .unwrap();
    let list = ListId::new();
    log.submit(env(ListOp::Create {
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
