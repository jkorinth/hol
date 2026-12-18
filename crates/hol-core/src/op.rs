// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ImageId, ItemId, ListId, OpId, StoreId};
use crate::model::Quantity;

/// A single, field-level state change, grouped by the entity it targets.
///
/// Ops are small so that concurrent edits of different fields never conflict;
/// concurrent edits of the same field resolve to the op the server saw last.
///
/// JSON form: `{"entity": "item", "type": "set_name", "id": "…", "name": "…"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "entity", rename_all = "snake_case")]
pub enum Op {
    Category(CategoryOp),
    Item(ItemOp),
    List(ListOp),
    Entry(EntryOp),
    Store(StoreOp),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CategoryOp {
    Create {
        id: CategoryId,
        name: String,
    },
    Rename {
        id: CategoryId,
        name: String,
    },
    /// Deletes the category. Its items become uncategorized.
    Delete {
        id: CategoryId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemOp {
    Create {
        id: ItemId,
        name: String,
        category: Option<CategoryId>,
    },
    SetName {
        id: ItemId,
        name: String,
    },
    SetDetails {
        id: ItemId,
        details: String,
    },
    SetCategory {
        id: ItemId,
        category: Option<CategoryId>,
    },
    SetImage {
        id: ItemId,
        image: Option<ImageId>,
    },
    SetBarcode {
        id: ItemId,
        barcode: Option<String>,
    },
    /// Since protocol 1.1.
    SetStore {
        id: ItemId,
        store: Option<StoreId>,
    },
    /// Deletes the item and removes it from all lists.
    Delete {
        id: ItemId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ListOp {
    Create {
        id: ListId,
        name: String,
    },
    Rename {
        id: ListId,
        name: String,
    },
    /// Deletes the list and all its entries.
    Delete {
        id: ListId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntryOp {
    /// Adds an item to a list. If the item is already on the list, the
    /// existing entry is reopened and updated instead, and `id` becomes an
    /// alias for it (see [`crate::State::entry_aliases`]).
    Add {
        id: EntryId,
        list: ListId,
        item: ItemId,
        quantity: Option<Quantity>,
        note: String,
    },
    SetQuantity {
        id: EntryId,
        quantity: Option<Quantity>,
    },
    SetNote {
        id: EntryId,
        note: String,
    },
    Check {
        id: EntryId,
    },
    Uncheck {
        id: EntryId,
    },
    Remove {
        id: EntryId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StoreOp {
    Create { id: StoreId, name: String },
    Rename { id: StoreId, name: String },
    SetCategoryOrder { id: StoreId, order: Vec<CategoryId> },
    Delete { id: StoreId },
}

macro_rules! impl_from {
    ($($inner:ident => $variant:ident),*) => {$(
        impl From<$inner> for Op {
            fn from(op: $inner) -> Self {
                Self::$variant(op)
            }
        }
    )*};
}

impl_from!(
    CategoryOp => Category,
    ItemOp => Item,
    ListOp => List,
    EntryOp => Entry,
    StoreOp => Store
);

/// An op as sent by a client. `op_id` makes retries idempotent.
///
/// Deserializing goes through [`Envelope::decode`], so older op versions are
/// upgraded transparently. Build new envelopes with [`Envelope::new`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "serde_json::Value")]
pub struct Envelope {
    /// Op format version, see [`crate::schema`]. Always current after decoding.
    pub v: u32,
    pub op_id: OpId,
    #[serde(flatten)]
    pub op: Op,
}

/// An op as accepted by the server, with its position in the log and the
/// server time it was applied at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoggedOp {
    pub seq: i64,
    pub at: crate::Timestamp,
    #[serde(flatten)]
    pub envelope: Envelope,
}

impl TryFrom<serde_json::Value> for Envelope {
    type Error = crate::schema::SchemaError;

    fn try_from(json: serde_json::Value) -> Result<Self, Self::Error> {
        Self::decode(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape_round_trips() {
        let id = ItemId::new();
        let env = Envelope::new(ItemOp::SetName {
            id,
            name: "Milk".into(),
        });
        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(json["entity"], "item");
        assert_eq!(json["type"], "set_name");
        assert_eq!(json["name"], "Milk");
        assert_eq!(serde_json::from_value::<Envelope>(json).unwrap(), env);
    }
}
