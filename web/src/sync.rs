// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Keeps the local [`Replica`] in sync with the server.
//!
//! Local changes are applied immediately and sent with `POST /ops`. The
//! server's op stream arrives over a WebSocket; after (re)connecting, missed
//! ops are fetched with `GET /ops?since=` and unconfirmed ops are resent.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::Duration;

use hol_core::{Envelope, Op, OpId, Received, Replica, Timestamp};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{MessageEvent, WebSocket};

use crate::api::{self, ApiError, SubmitResult};
use crate::i18n::texts;

/// Page size of `GET /ops`, see the server.
const PAGE: usize = 1000;
const MAX_BACKOFF_MS: u32 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Online,
    Offline,
}

#[derive(Clone, Copy)]
pub struct Sync {
    pub replica: RwSignal<Replica>,
    pub status: RwSignal<Status>,
    /// Last error to show to the user.
    pub error: RwSignal<Option<String>>,
    /// Set when the server no longer accepts our session.
    pub logged_out: RwSignal<bool>,
    /// Set when the server speaks another protocol major, to whether it is
    /// ahead. Sync stops.
    pub incompatible: RwSignal<Option<bool>>,
}

thread_local! {
    static SOCKET: RefCell<Option<WebSocket>> = const { RefCell::new(None) };
    static BACKOFF_MS: Cell<u32> = const { Cell::new(1000) };
    /// Pending ops the server has accepted but not yet streamed back.
    static SENT: RefCell<HashSet<OpId>> = RefCell::new(HashSet::new());
    /// Whether a flush is running. Only one batch is in flight at a time, so
    /// ops reach the server in the order they were made.
    static FLUSHING: Cell<bool> = const { Cell::new(false) };
    /// Whether the user was told about skipped ops of a newer protocol minor.
    static TOLD_SKIPPED: Cell<bool> = const { Cell::new(false) };
}

#[allow(clippy::cast_possible_truncation)]
fn now() -> Timestamp {
    Timestamp(js_sys::Date::now() as i64)
}

fn socket_open() -> bool {
    SOCKET.with_borrow(|s| {
        s.as_ref()
            .is_some_and(|ws| ws.ready_state() == WebSocket::OPEN)
    })
}

fn ws_url() -> String {
    let loc = window().location();
    let scheme = if loc.protocol().as_deref() == Ok("https:") {
        "wss"
    } else {
        "ws"
    };
    format!("{scheme}://{}/api/v1/ws", loc.host().unwrap_or_default())
}

impl Sync {
    /// Loads the state and starts following the server.
    pub fn start() -> Self {
        let sync = Self {
            replica: RwSignal::new(Replica::default()),
            status: RwSignal::new(Status::Connecting),
            error: RwSignal::new(None),
            logged_out: RwSignal::new(false),
            incompatible: RwSignal::new(None),
        };
        spawn_local(async move {
            match api::state().await {
                Ok(s) => sync.replica.set(Replica::new(s.seq, s.state)),
                Err(e) => sync.fail(&e),
            }
            sync.connect();
        });
        sync
    }

    fn fail(self, e: &ApiError) {
        match e {
            ApiError::Unauthorized => self.logged_out.set(true),
            ApiError::Network => self.status.set(Status::Offline),
            ApiError::Server(msg) => self.error.set(Some(msg.clone())),
            ApiError::NotFound => self.error.set(Some("not found".into())),
            ApiError::Incompatible { newer } => self.incompatible.set(Some(*newer)),
        }
    }

    /// Feeds server ops to the replica, stopping at the first one it cannot
    /// decode. `Ok(true)` if ops are missing before them.
    fn receive(self, ops: Vec<serde_json::Value>) -> Result<bool, ()> {
        let (mut gap, mut skipped, mut failed) = (false, false, None);
        self.replica.try_update(|r| {
            for op in ops {
                match r.receive_json(op) {
                    Ok(Received::Gap { .. }) => gap = true,
                    Ok(Received::Skipped) => skipped = true,
                    Ok(_) => {}
                    Err(e) => {
                        failed = Some(e.to_string());
                        break;
                    }
                }
            }
        });
        if failed.is_some() {
            self.error.set(failed);
            return Err(());
        }
        if skipped && !TOLD_SKIPPED.replace(true) {
            self.error.set(Some(texts().newer_changes.into()));
        }
        Ok(gap)
    }

    /// Applies a change locally and sends it to the server.
    pub fn apply(self, op: impl Into<Op>) {
        let op = op.into();
        match self.replica.try_update(|r| r.local(op, now())) {
            Some(Ok(_)) => self.flush(),
            Some(Err(e)) => self.error.set(Some(e.to_string())),
            None => {}
        }
    }

    /// Sends pending ops that were not sent yet, in order, one batch at a
    /// time.
    fn flush(self) {
        if FLUSHING.replace(true) {
            return;
        }
        spawn_local(async move {
            loop {
                let batch: Vec<Envelope> = self.replica.with_untracked(|r| {
                    SENT.with_borrow_mut(|sent| {
                        sent.retain(|id| r.pending().any(|e| e.op_id == *id));
                        r.pending()
                            .filter(|e| !sent.contains(&e.op_id))
                            .cloned()
                            .collect()
                    })
                });
                if batch.is_empty() {
                    break;
                }
                match api::submit(&batch).await {
                    Ok(results) => {
                        if socket_open() {
                            self.status.set(Status::Online);
                        }
                        SENT.with_borrow_mut(|sent| sent.extend(batch.iter().map(|e| e.op_id)));
                        for result in results {
                            if let SubmitResult::Rejected { op_id, error } = result {
                                if let Some(op_id) = op_id {
                                    self.replica.update(|r| r.reject(op_id));
                                }
                                self.error.set(Some(error));
                            }
                        }
                    }
                    // Kept as pending and retried.
                    Err(e) => {
                        self.fail(&e);
                        if e == ApiError::Network {
                            set_timeout(move || self.flush(), Duration::from_secs(3));
                        }
                        break;
                    }
                }
            }
            FLUSHING.set(false);
            // Without a live socket, fetch the confirmations ourselves.
            if self.status.get_untracked() != Status::Online {
                self.catch_up().await;
            }
        });
    }

    async fn catch_up(self) {
        loop {
            let seq = self.replica.with_untracked(Replica::seq);
            match api::ops_since(seq).await {
                Ok(ops) => {
                    let n = ops.len();
                    if self.receive(ops).is_err() || n < PAGE {
                        break;
                    }
                }
                Err(e) => {
                    self.fail(&e);
                    break;
                }
            }
        }
    }

    fn on_message(self, text: &str) {
        let Ok(op) = serde_json::from_str(text) else {
            return;
        };
        if self.receive(vec![op]) == Ok(true) {
            spawn_local(self.catch_up());
        }
    }

    fn connect(self) {
        if self.logged_out.get_untracked() || self.incompatible.get_untracked().is_some() {
            return;
        }
        self.status.set(Status::Connecting);
        let Ok(ws) = WebSocket::new(&ws_url()) else {
            self.reconnect_later();
            return;
        };

        let on_open = Closure::<dyn FnMut()>::new(move || {
            BACKOFF_MS.set(1000);
            self.status.set(Status::Online);
            spawn_local(async move {
                self.catch_up().await;
                // Resend everything unconfirmed; the server ignores duplicates.
                SENT.with_borrow_mut(HashSet::clear);
                self.flush();
            });
        });
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(text) = e.data().as_string() {
                self.on_message(&text);
            }
        });
        let on_close = Closure::<dyn FnMut()>::new(move || {
            self.status.set(Status::Offline);
            SOCKET.with_borrow_mut(|s| *s = None);
            // A rejected handshake looks like a closed socket; check why.
            spawn_local(async move {
                match api::me().await {
                    Err(ApiError::Unauthorized) => self.logged_out.set(true),
                    Err(e @ ApiError::Incompatible { .. }) => self.fail(&e),
                    _ => self.reconnect_later(),
                }
            });
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        // The handlers live as long as the page.
        on_open.forget();
        on_message.forget();
        on_close.forget();
        SOCKET.with_borrow_mut(|s| *s = Some(ws));
    }

    fn reconnect_later(self) {
        let delay = BACKOFF_MS.get();
        BACKOFF_MS.set((delay * 2).min(MAX_BACKOFF_MS));
        set_timeout(move || self.connect(), Duration::from_millis(delay.into()));
    }
}
