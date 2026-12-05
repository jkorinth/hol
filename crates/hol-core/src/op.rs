// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ImageId, ItemId, ListId, OpId, StoreId};
use crate::model::Quantity;

/// A single, field-level state change.
///
/// Ops are small so that concurrent edits of different fields never conflict;
/// concurrent edits of the same field resolve to the op the server saw last.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Op {
    CreateCategory {
        id: CategoryId,
        name: String,
    },
    RenameCategory {
        id: CategoryId,
        name: String,
    },

    CreateItem {
        id: ItemId,
        name: String,
        category: Option<CategoryId>,
    },
    SetItemName {
        id: ItemId,
        name: String,
    },
    SetItemDetails {
        id: ItemId,
        details: String,
    },
    SetItemCategory {
        id: ItemId,
        category: Option<CategoryId>,
    },
    SetItemImage {
        id: ItemId,
        image: Option<ImageId>,
    },
    SetItemBarcode {
        id: ItemId,
        barcode: Option<String>,
    },

    CreateList {
        id: ListId,
        name: String,
    },
    RenameList {
        id: ListId,
        name: String,
    },
    DeleteList {
        id: ListId,
    },

    /// Adds an item to a list. If the item is already on the list, the
    /// existing entry is reopened and updated instead.
    AddEntry {
        id: EntryId,
        list: ListId,
        item: ItemId,
        quantity: Option<Quantity>,
        note: String,
    },
    SetEntryQuantity {
        id: EntryId,
        quantity: Option<Quantity>,
    },
    SetEntryNote {
        id: EntryId,
        note: String,
    },
    CheckEntry {
        id: EntryId,
    },
    UncheckEntry {
        id: EntryId,
    },
    RemoveEntry {
        id: EntryId,
    },

    CreateStore {
        id: StoreId,
        name: String,
    },
    RenameStore {
        id: StoreId,
        name: String,
    },
    SetStoreCategoryOrder {
        id: StoreId,
        order: Vec<CategoryId>,
    },
    DeleteStore {
        id: StoreId,
    },
}

/// An op as sent by a client. `op_id` makes retries idempotent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub op_id: OpId,
    #[serde(flatten)]
    pub op: Op,
}
