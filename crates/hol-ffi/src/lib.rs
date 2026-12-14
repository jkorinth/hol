// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `hol-core` replica for native apps.
//!
//! The app does the networking; everything that touches the data happens
//! here, so the iOS app behaves exactly like the web UI. The app passes the
//! server's JSON in as it arrives and sends what [`Core::next_batch`]
//! returns:
//!
//! 1. `GET /api/v1/state` → [`Core::load`].
//! 2. WebSocket messages → [`Core::receive`]; on [`Received::Gap`], and after
//!    each (re)connect, page through `GET /api/v1/ops?since=` with
//!    [`Core::receive_page`], then [`Core::resend_all`].
//! 3. After each change, and until it returns `None`: `POST /api/v1/ops` with
//!    [`Core::next_batch`], then pass the answer to [`Core::submitted`].

use std::collections::HashSet;
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use hol_core::search::search;
use hol_core::{
    EntryId, EntryOp, Envelope, ItemId, ItemOp, ListId, LoggedOp, Op, OpId, Replica, State,
    StoreId, Timestamp, Unit, list_view,
};
use serde::Deserialize;
use uuid::Uuid;

uniffi::setup_scaffolding!();

/// Page size of `GET /api/v1/ops`, see the server.
pub const PAGE: u32 = 1000;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    /// The change is not allowed, e.g. an empty name.
    #[error("{message}")]
    Invalid { message: String },
    /// The server sent something this version does not understand.
    #[error("{message}")]
    Protocol { message: String },
}

fn protocol(e: impl std::fmt::Display) -> CoreError {
    CoreError::Protocol {
        message: e.to_string(),
    }
}

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::Invalid {
        message: e.to_string(),
    }
}

fn uuid(s: &str) -> Result<Uuid, CoreError> {
    Uuid::from_str(s).map_err(protocol)
}

/// Result of a streamed op.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Received {
    /// Applied; refresh the views.
    Applied,
    /// Already known.
    Duplicate,
    /// Ops are missing: page through `GET /api/v1/ops?since=`.
    Gap,
}

#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct Named {
    pub id: String,
    pub name: String,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct Quantity {
    pub amount: f64,
    /// `piece`, `pack`, `gram`, `kilogram`, `milliliter` or `liter`.
    pub unit: String,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct Row {
    /// Entry ID.
    pub id: String,
    pub item: String,
    pub name: String,
    pub details: String,
    pub quantity: Option<Quantity>,
    pub note: String,
    /// Image ID, served at `/api/v1/images/{id}`.
    pub image: Option<String>,
}

/// A category's part of a list, in walking order. (Not `Section`: that
/// would shadow `SwiftUI`'s.)
#[derive(Debug, PartialEq, uniffi::Record)]
pub struct Aisle {
    /// Category name; `None` for uncategorized items.
    pub category: Option<String>,
    pub rows: Vec<Row>,
}

/// A list as shown while shopping.
#[derive(Debug, PartialEq, uniffi::Record)]
pub struct Shopping {
    /// Open entries by category, in the store's walking order.
    pub open: Vec<Aisle>,
    /// Checked entries, most recent first.
    pub done: Vec<Row>,
}

#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct Suggestion {
    pub item: String,
    pub name: String,
    pub image: Option<String>,
    /// Already open on the list.
    pub on_list: bool,
}

#[derive(Deserialize)]
struct Snapshot {
    seq: i64,
    state: State,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SubmitResult {
    Accepted {
        #[allow(dead_code)]
        seq: i64,
    },
    Rejected {
        op_id: Option<OpId>,
        error: String,
    },
}

#[derive(Default)]
struct Inner {
    replica: Replica,
    /// Pending ops the server accepted but has not streamed back yet.
    sent: HashSet<OpId>,
}

/// The local replica of all lists.
#[derive(Default, uniffi::Object)]
pub struct Core {
    inner: Mutex<Inner>,
}

fn now() -> Timestamp {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    Timestamp(i64::try_from(ms).unwrap_or(i64::MAX))
}

fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Piece => "piece",
        Unit::Pack => "pack",
        Unit::Gram => "gram",
        Unit::Kilogram => "kilogram",
        Unit::Milliliter => "milliliter",
        Unit::Liter => "liter",
    }
}

fn row(state: &State, entry: EntryId) -> Option<Row> {
    let e = state.entries.get(&entry)?;
    let item = state.items.get(&e.item)?;
    Some(Row {
        id: entry.to_string(),
        item: item.id.to_string(),
        name: item.name.clone(),
        details: item.details.clone(),
        quantity: e.quantity.map(|q| Quantity {
            amount: q.amount,
            unit: unit_name(q.unit).into(),
        }),
        note: e.note.clone(),
        image: item.image.map(|i| i.to_string()),
    })
}

fn sorted(mut v: Vec<Named>) -> Vec<Named> {
    v.sort_by_cached_key(|n| (n.name.to_lowercase(), n.id.clone()));
    v
}

impl Core {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves a consistent replica: every
        // method changes it in one step.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn apply(&self, op: impl Into<Op>) -> Result<(), CoreError> {
        self.lock()
            .replica
            .local(op, now())
            .map(|_| ())
            .map_err(invalid)
    }
}

#[uniffi::export]
impl Core {
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// Replaces the confirmed state with a `GET /api/v1/state` answer.
    /// Pending changes are kept.
    pub fn load(&self, snapshot: &str) -> Result<(), CoreError> {
        let s: Snapshot = serde_json::from_str(snapshot).map_err(protocol)?;
        self.lock().replica.reset(s.seq, s.state);
        Ok(())
    }

    /// Sequence number for `GET /api/v1/ops?since=`.
    pub fn seq(&self) -> i64 {
        self.lock().replica.seq()
    }

    /// Feeds one op from the WebSocket.
    pub fn receive(&self, op: &str) -> Result<Received, CoreError> {
        let op: LoggedOp = serde_json::from_str(op).map_err(protocol)?;
        Ok(match self.lock().replica.receive(&op) {
            hol_core::Received::Applied => Received::Applied,
            hol_core::Received::Duplicate => Received::Duplicate,
            hol_core::Received::Gap { .. } => Received::Gap,
        })
    }

    /// Feeds a `GET /api/v1/ops` page. Returns whether more pages follow.
    pub fn receive_page(&self, ops: &str) -> Result<bool, CoreError> {
        let ops: Vec<LoggedOp> = serde_json::from_str(ops).map_err(protocol)?;
        let mut inner = self.lock();
        for op in &ops {
            inner.replica.receive(op);
        }
        Ok(ops.len() >= PAGE as usize)
    }

    /// The body of the next `POST /api/v1/ops`: pending changes not sent
    /// yet, oldest first. `None` when there is nothing to send. Send one
    /// batch at a time, so changes reach the server in order.
    pub fn next_batch(&self) -> Option<String> {
        let mut inner = self.lock();
        let Inner { replica, sent } = &mut *inner;
        sent.retain(|id| replica.pending().any(|e| e.op_id == *id));
        let batch: Vec<&Envelope> = replica
            .pending()
            .filter(|e| !sent.contains(&e.op_id))
            .collect();
        if batch.is_empty() {
            return None;
        }
        serde_json::to_string(&batch).ok()
    }

    /// Records the server's answer to a batch from [`Core::next_batch`].
    /// Returns the errors of rejected changes, which are dropped.
    pub fn submitted(&self, batch: &str, answer: &str) -> Result<Vec<String>, CoreError> {
        let batch: Vec<Envelope> = serde_json::from_str(batch).map_err(protocol)?;
        let results: Vec<SubmitResult> = serde_json::from_str(answer).map_err(protocol)?;
        let mut inner = self.lock();
        inner.sent.extend(batch.iter().map(|e| e.op_id));
        let mut errors = Vec::new();
        for r in results {
            if let SubmitResult::Rejected { op_id, error } = r {
                if let Some(op_id) = op_id {
                    inner.replica.reject(op_id);
                }
                errors.push(error);
            }
        }
        Ok(errors)
    }

    /// Marks all pending changes as unsent, after reconnecting. The server
    /// ignores changes it already has.
    pub fn resend_all(&self) {
        self.lock().sent.clear();
    }

    /// Changes the server has not confirmed yet.
    pub fn pending(&self) -> u32 {
        u32::try_from(self.lock().replica.pending().count()).unwrap_or(u32::MAX)
    }

    pub fn lists(&self) -> Vec<Named> {
        let inner = self.lock();
        sorted(
            inner
                .replica
                .view()
                .lists
                .values()
                .map(|l| Named {
                    id: l.id.to_string(),
                    name: l.name.clone(),
                })
                .collect(),
        )
    }

    pub fn stores(&self) -> Vec<Named> {
        let inner = self.lock();
        sorted(
            inner
                .replica
                .view()
                .stores
                .values()
                .map(|s| Named {
                    id: s.id.to_string(),
                    name: s.name.clone(),
                })
                .collect(),
        )
    }

    /// `list` ordered for walking through `store`.
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes owned options
    pub fn shopping(&self, list: &str, store: Option<String>) -> Result<Shopping, CoreError> {
        let list = ListId(uuid(list)?);
        let store = store.as_deref().map(uuid).transpose()?.map(StoreId);
        let inner = self.lock();
        let state = inner.replica.view();
        let view = list_view(state, list, store);
        Ok(Shopping {
            open: view
                .open
                .into_iter()
                .map(|(c, entries)| Aisle {
                    category: c
                        .and_then(|c| state.categories.get(&c))
                        .map(|c| c.name.clone()),
                    rows: entries.into_iter().filter_map(|e| row(state, e)).collect(),
                })
                .collect(),
            done: view
                .done
                .into_iter()
                .filter_map(|e| row(state, e))
                .collect(),
        })
    }

    /// Items matching `query`, best first.
    pub fn suggest(&self, list: &str, query: &str) -> Result<Vec<Suggestion>, CoreError> {
        let list = ListId(uuid(list)?);
        let inner = self.lock();
        let state = inner.replica.view();
        Ok(search(state, query, 8)
            .into_iter()
            .filter_map(|item| state.items.get(&item))
            .map(|item| Suggestion {
                item: item.id.to_string(),
                name: item.name.clone(),
                image: item.image.map(|i| i.to_string()),
                on_list: state
                    .entries
                    .values()
                    .any(|e| e.list == list && e.item == item.id && e.checked_at.is_none()),
            })
            .collect())
    }

    /// Puts an entry into the cart, or takes it out again.
    pub fn toggle(&self, entry: &str) -> Result<(), CoreError> {
        let id = EntryId(uuid(entry)?);
        let checked = {
            let inner = self.lock();
            let state = inner.replica.view();
            let id = state.entry_aliases.get(&id).unwrap_or(&id);
            state
                .entries
                .get(id)
                .ok_or_else(|| invalid("entry not found"))?
                .checked_at
                .is_some()
        };
        if checked {
            self.apply(EntryOp::Uncheck { id })
        } else {
            self.apply(EntryOp::Check { id })
        }
    }

    /// Adds an item to a list, or reopens it there. Returns the entry ID.
    pub fn add(&self, list: &str, item: &str) -> Result<String, CoreError> {
        let id = EntryId::new();
        self.apply(EntryOp::Add {
            id,
            list: ListId(uuid(list)?),
            item: ItemId(uuid(item)?),
            quantity: None,
            note: String::new(),
        })?;
        Ok(id.to_string())
    }

    /// Creates an item named `name`, with a suggested category, and adds
    /// it to the list. Returns the entry ID.
    pub fn create(&self, list: &str, name: &str) -> Result<String, CoreError> {
        let name = name.trim().to_owned();
        let item = ItemId::new();
        let category = hol_core::suggest::category(self.lock().replica.view(), &name);
        self.apply(ItemOp::Create {
            id: item,
            name,
            category,
        })?;
        self.add(list, &item.to_string())
    }

    /// Removes an entry from its list.
    pub fn remove(&self, entry: &str) -> Result<(), CoreError> {
        self.apply(EntryOp::Remove {
            id: EntryId(uuid(entry)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hol_core::{ListOp, StoreOp};

    /// A server answering like the real one, for the ops of one client.
    struct Server {
        log: Vec<LoggedOp>,
    }

    impl Server {
        fn submit(&mut self, batch: &str) -> String {
            let batch: Vec<Envelope> = serde_json::from_str(batch).unwrap();
            let answer: Vec<_> = batch
                .into_iter()
                .map(|envelope| {
                    let seq = i64::try_from(self.log.len()).unwrap() + 1;
                    let op_id = envelope.op_id;
                    self.log.push(LoggedOp {
                        seq,
                        at: Timestamp(seq),
                        envelope,
                    });
                    serde_json::json!({"op_id": op_id, "seq": seq})
                })
                .collect();
            serde_json::to_string(&answer).unwrap()
        }

        fn stream(&self, from: usize) -> Vec<String> {
            self.log[from..]
                .iter()
                .map(|op| serde_json::to_string(op).unwrap())
                .collect()
        }
    }

    fn flush(core: &Core, server: &mut Server) {
        while let Some(batch) = core.next_batch() {
            let answer = server.submit(&batch);
            assert!(core.submitted(&batch, &answer).unwrap().is_empty());
        }
    }

    #[test]
    fn shopping_round_trip() {
        let core = Core::new();
        core.load(r#"{"seq": 0, "state": {"categories": {}, "items": {}, "lists": {}, "entries": {}, "stores": {}}}"#)
            .unwrap();
        let list = ListId::new();
        let store = StoreId::new();
        core.apply(ListOp::Create {
            id: list,
            name: "Weekly".into(),
        })
        .unwrap();
        core.apply(StoreOp::Create {
            id: store,
            name: "Corner".into(),
        })
        .unwrap();
        let list = list.to_string();
        let milk = core.create(&list, "Milk").unwrap();
        core.create(&list, "Bread").unwrap();
        assert_eq!(core.pending(), 6);
        assert_eq!(core.lists()[0].name, "Weekly");

        let mut server = Server { log: Vec::new() };
        flush(&core, &mut server);
        // Sent, but not confirmed until streamed back.
        assert_eq!(core.pending(), 6);
        assert!(core.next_batch().is_none());
        for op in server.stream(0) {
            assert_eq!(core.receive(&op).unwrap(), Received::Applied);
        }
        assert_eq!(core.pending(), 0);
        assert_eq!(core.seq(), 6);

        core.toggle(&milk).unwrap();
        let view = core.shopping(&list, Some(store.to_string())).unwrap();
        assert_eq!(view.open[0].rows[0].name, "Bread");
        assert_eq!(view.done[0].name, "Milk");
        core.toggle(&milk).unwrap();
        assert!(core.shopping(&list, None).unwrap().done.is_empty());

        let hits = core.suggest(&list, "mil").unwrap();
        assert_eq!(hits[0].name, "Milk");
        assert!(hits[0].on_list);

        // A gap is reported, and a page fills it.
        flush(&core, &mut server);
        let ops = server.stream(6);
        assert_eq!(core.receive(&ops[1]).unwrap(), Received::Gap);
        let page = format!("[{}]", ops.join(","));
        assert!(!core.receive_page(&page).unwrap());
        assert_eq!(core.seq(), 8);
        assert_eq!(core.pending(), 0);
    }

    #[test]
    fn demo_data_of_the_app_loads() {
        let core = Core::new();
        core.load(include_str!("../../../ios/Hol/Resources/demo.json"))
            .unwrap();
        let lists = core.lists();
        assert_eq!(lists.len(), 2);
        let store = core.stores()[0].id.clone();
        let view = core.shopping(&lists[1].id, Some(store)).unwrap();
        assert_eq!(view.open[0].category.as_deref(), Some("Obst & Gemüse"));
        assert_eq!(view.done.len(), 2);
    }

    #[test]
    fn rejected_changes_are_dropped() {
        let core = Core::new();
        let list = ListId::new();
        core.apply(ListOp::Create {
            id: list,
            name: "Weekly".into(),
        })
        .unwrap();
        let batch = core.next_batch().unwrap();
        let errors = core
            .submitted(&batch, r#"[{"op_id": null, "error": "nope"}]"#)
            .unwrap();
        assert_eq!(errors, ["nope"]);
        assert!(core.create(&list.to_string(), "  ").is_err());
        assert!(matches!(core.load("{}"), Err(CoreError::Protocol { .. })));
    }
}
