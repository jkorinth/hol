// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ImageId, ItemId, ListId, StoreId};

/// Milliseconds since the Unix epoch, assigned by the server.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Timestamp(pub i64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
}

/// A catalog item. Exists once and can appear in any number of lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: ItemId,
    pub name: String,
    pub details: String,
    pub category: Option<CategoryId>,
    pub image: Option<ImageId>,
    pub barcode: Option<String>,
    /// Where the item is usually bought. Added in protocol 1.1.
    #[serde(default)]
    pub store: Option<StoreId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    pub id: ListId,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Piece,
    Pack,
    Gram,
    Kilogram,
    Milliliter,
    Liter,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub amount: f64,
    pub unit: Unit,
}

/// An item on a specific list, with list-specific quantity and note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: EntryId,
    pub list: ListId,
    pub item: ItemId,
    pub quantity: Option<Quantity>,
    pub note: String,
    /// Set when the entry was put into the cart.
    pub checked_at: Option<Timestamp>,
}

/// A store defines the order in which categories are walked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    pub id: StoreId,
    pub name: String,
    pub category_order: Vec<CategoryId>,
}
