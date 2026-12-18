// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Replays frozen op logs of every format version. If this fails, a change
//! broke existing databases: add a migration instead of changing old ops.

use hol_core::{EntryId, Envelope, ItemId, ListId, State, StoreId, Timestamp, Unit};
use serde_json::Value;
use uuid::Uuid;

fn id(n: u64) -> Uuid {
    Uuid::parse_str(&format!("01900000-0000-7000-8000-{n:012}")).unwrap()
}

fn replay(log: &str) -> State {
    let mut state = State::default();
    for (n, line) in log.lines().enumerate() {
        let mut json: Value = serde_json::from_str(line).unwrap();
        let at = Timestamp(
            json.as_object_mut()
                .unwrap()
                .remove("at")
                .unwrap()
                .as_i64()
                .unwrap(),
        );
        let env = Envelope::decode(json).unwrap_or_else(|e| panic!("line {}: {e}", n + 1));
        state
            .apply(&env.op, at)
            .unwrap_or_else(|e| panic!("line {}: {e}", n + 1));
    }
    state
}

#[test]
fn v1() {
    let s = replay(include_str!("fixtures/ops-v1.jsonl"));

    assert_eq!(s.categories.len(), 2);
    assert_eq!(s.items.len(), 2);
    assert_eq!(s.lists.len(), 1);
    assert_eq!(s.lists[&ListId(id(1))].name, "Weekly");

    let peas = &s.items[&ItemId(id(3))];
    assert_eq!(peas.name, "Garden peas");
    assert_eq!(peas.details, "450 g bag");
    assert_eq!(peas.barcode.as_deref(), Some("4000000000000"));
    assert_eq!(peas.store, Some(StoreId(id(6))));

    // Re-adding apples reopened the existing entry instead of creating a new
    // one; that entry was removed afterwards.
    assert_eq!(s.entries.len(), 1);
    let peas_entry = &s.entries[&EntryId(id(8))];
    assert_eq!(peas_entry.note, "organic");
    assert_eq!(peas_entry.quantity.unwrap().unit, Unit::Pack);
    assert_eq!(peas_entry.checked_at, Some(Timestamp(1_700_000_018_000)));

    let store = &s.stores[&StoreId(id(6))];
    assert_eq!(store.name, "Market");
    assert_eq!(store.category_order.len(), 2);
}
