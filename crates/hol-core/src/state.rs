// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ItemId, ListId, StoreId};
use crate::model::{Category, Entry, Item, List, Store, Timestamp};
use crate::op::Op;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    #[error("{0} {1} not found")]
    NotFound(&'static str, String),
    #[error("{0} {1} already exists")]
    AlreadyExists(&'static str, String),
    #[error("name must not be empty")]
    EmptyName,
}

/// The complete, materialized state of a hol instance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub categories: BTreeMap<CategoryId, Category>,
    pub items: BTreeMap<ItemId, Item>,
    pub lists: BTreeMap<ListId, List>,
    pub entries: BTreeMap<EntryId, Entry>,
    pub stores: BTreeMap<StoreId, Store>,
}

fn name(s: &str) -> Result<String, ApplyError> {
    let s = s.trim();
    if s.is_empty() {
        Err(ApplyError::EmptyName)
    } else {
        Ok(s.to_owned())
    }
}

fn get_mut<'a, K: Ord + std::fmt::Display, V>(
    map: &'a mut BTreeMap<K, V>,
    kind: &'static str,
    id: &K,
) -> Result<&'a mut V, ApplyError> {
    map.get_mut(id)
        .ok_or_else(|| ApplyError::NotFound(kind, id.to_string()))
}

fn ensure_new<K: Ord + std::fmt::Display, V>(
    map: &BTreeMap<K, V>,
    kind: &'static str,
    id: &K,
) -> Result<(), ApplyError> {
    if map.contains_key(id) {
        Err(ApplyError::AlreadyExists(kind, id.to_string()))
    } else {
        Ok(())
    }
}

impl State {
    fn ensure_category(&self, id: Option<&CategoryId>) -> Result<(), ApplyError> {
        match id {
            Some(id) if !self.categories.contains_key(id) => {
                Err(ApplyError::NotFound("category", id.to_string()))
            }
            _ => Ok(()),
        }
    }

    /// Applies `op` at server time `at`. On error the state is unchanged.
    #[allow(clippy::too_many_lines)]
    pub fn apply(&mut self, op: &Op, at: Timestamp) -> Result<(), ApplyError> {
        match op {
            Op::CreateCategory { id, name: n } => {
                ensure_new(&self.categories, "category", id)?;
                let name = name(n)?;
                self.categories.insert(*id, Category { id: *id, name });
            }
            Op::RenameCategory { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.categories, "category", id)?.name = name;
            }

            Op::CreateItem {
                id,
                name: n,
                category,
            } => {
                ensure_new(&self.items, "item", id)?;
                self.ensure_category(category.as_ref())?;
                let name = name(n)?;
                self.items.insert(
                    *id,
                    Item {
                        id: *id,
                        name,
                        details: String::new(),
                        category: *category,
                        image: None,
                        barcode: None,
                    },
                );
            }
            Op::SetItemName { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.items, "item", id)?.name = name;
            }
            Op::SetItemDetails { id, details } => {
                get_mut(&mut self.items, "item", id)?.details = details.trim().to_owned();
            }
            Op::SetItemCategory { id, category } => {
                self.ensure_category(category.as_ref())?;
                get_mut(&mut self.items, "item", id)?.category = *category;
            }
            Op::SetItemImage { id, image } => {
                get_mut(&mut self.items, "item", id)?.image = *image;
            }
            Op::SetItemBarcode { id, barcode } => {
                get_mut(&mut self.items, "item", id)?.barcode = barcode.clone();
            }

            Op::CreateList { id, name: n } => {
                ensure_new(&self.lists, "list", id)?;
                let name = name(n)?;
                self.lists.insert(*id, List { id: *id, name });
            }
            Op::RenameList { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.lists, "list", id)?.name = name;
            }
            Op::DeleteList { id } => {
                self.lists
                    .remove(id)
                    .ok_or_else(|| ApplyError::NotFound("list", id.to_string()))?;
                self.entries.retain(|_, e| e.list != *id);
            }

            Op::AddEntry {
                id,
                list,
                item,
                quantity,
                note,
            } => {
                if !self.lists.contains_key(list) {
                    return Err(ApplyError::NotFound("list", list.to_string()));
                }
                if !self.items.contains_key(item) {
                    return Err(ApplyError::NotFound("item", item.to_string()));
                }
                if let Some(existing) = self
                    .entries
                    .values_mut()
                    .find(|e| e.list == *list && e.item == *item)
                {
                    existing.checked_at = None;
                    if quantity.is_some() {
                        existing.quantity = *quantity;
                    }
                    if !note.trim().is_empty() {
                        note.trim().clone_into(&mut existing.note);
                    }
                } else {
                    ensure_new(&self.entries, "entry", id)?;
                    self.entries.insert(
                        *id,
                        Entry {
                            id: *id,
                            list: *list,
                            item: *item,
                            quantity: *quantity,
                            note: note.trim().to_owned(),
                            checked_at: None,
                        },
                    );
                }
            }
            Op::SetEntryQuantity { id, quantity } => {
                get_mut(&mut self.entries, "entry", id)?.quantity = *quantity;
            }
            Op::SetEntryNote { id, note } => {
                get_mut(&mut self.entries, "entry", id)?.note = note.trim().to_owned();
            }
            Op::CheckEntry { id } => {
                get_mut(&mut self.entries, "entry", id)?.checked_at = Some(at);
            }
            Op::UncheckEntry { id } => {
                get_mut(&mut self.entries, "entry", id)?.checked_at = None;
            }
            Op::RemoveEntry { id } => {
                self.entries
                    .remove(id)
                    .ok_or_else(|| ApplyError::NotFound("entry", id.to_string()))?;
            }

            Op::CreateStore { id, name: n } => {
                ensure_new(&self.stores, "store", id)?;
                let name = name(n)?;
                self.stores.insert(
                    *id,
                    Store {
                        id: *id,
                        name,
                        category_order: Vec::new(),
                    },
                );
            }
            Op::RenameStore { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.stores, "store", id)?.name = name;
            }
            Op::SetStoreCategoryOrder { id, order } => {
                for c in order {
                    self.ensure_category(Some(c))?;
                }
                let mut deduped = Vec::with_capacity(order.len());
                for c in order {
                    if !deduped.contains(c) {
                        deduped.push(*c);
                    }
                }
                get_mut(&mut self.stores, "store", id)?.category_order = deduped;
            }
            Op::DeleteStore { id } => {
                self.stores
                    .remove(id)
                    .ok_or_else(|| ApplyError::NotFound("store", id.to_string()))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (State, ListId, ItemId) {
        let mut s = State::default();
        let list = ListId::new();
        let item = ItemId::new();
        s.apply(
            &Op::CreateList {
                id: list,
                name: "Weekly".into(),
            },
            Timestamp(1),
        )
        .unwrap();
        s.apply(
            &Op::CreateItem {
                id: item,
                name: "Apples".into(),
                category: None,
            },
            Timestamp(2),
        )
        .unwrap();
        (s, list, item)
    }

    #[test]
    fn check_and_uncheck() {
        let (mut s, list, item) = setup();
        let e = EntryId::new();
        s.apply(
            &Op::AddEntry {
                id: e,
                list,
                item,
                quantity: None,
                note: String::new(),
            },
            Timestamp(3),
        )
        .unwrap();
        s.apply(&Op::CheckEntry { id: e }, Timestamp(4)).unwrap();
        assert_eq!(s.entries[&e].checked_at, Some(Timestamp(4)));
        s.apply(&Op::UncheckEntry { id: e }, Timestamp(5)).unwrap();
        assert_eq!(s.entries[&e].checked_at, None);
    }

    #[test]
    fn add_existing_item_reopens_entry() {
        let (mut s, list, item) = setup();
        let e = EntryId::new();
        s.apply(
            &Op::AddEntry {
                id: e,
                list,
                item,
                quantity: None,
                note: String::new(),
            },
            Timestamp(3),
        )
        .unwrap();
        s.apply(&Op::CheckEntry { id: e }, Timestamp(4)).unwrap();
        s.apply(
            &Op::AddEntry {
                id: EntryId::new(),
                list,
                item,
                quantity: None,
                note: "ripe".into(),
            },
            Timestamp(5),
        )
        .unwrap();
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[&e].checked_at, None);
        assert_eq!(s.entries[&e].note, "ripe");
    }

    #[test]
    fn same_item_on_two_lists() {
        let (mut s, list, item) = setup();
        let other = ListId::new();
        s.apply(
            &Op::CreateList {
                id: other,
                name: "Party".into(),
            },
            Timestamp(3),
        )
        .unwrap();
        for l in [list, other] {
            s.apply(
                &Op::AddEntry {
                    id: EntryId::new(),
                    list: l,
                    item,
                    quantity: None,
                    note: String::new(),
                },
                Timestamp(4),
            )
            .unwrap();
        }
        assert_eq!(s.entries.len(), 2);
    }

    #[test]
    fn failed_op_leaves_state_unchanged() {
        let (mut s, list, _) = setup();
        let before = s.clone();
        let err = s
            .apply(
                &Op::AddEntry {
                    id: EntryId::new(),
                    list,
                    item: ItemId::new(),
                    quantity: None,
                    note: String::new(),
                },
                Timestamp(3),
            )
            .unwrap_err();
        assert!(matches!(err, ApplyError::NotFound("item", _)));
        assert_eq!(s, before);
        assert_eq!(
            s.apply(
                &Op::RenameList {
                    id: list,
                    name: "  ".into()
                },
                Timestamp(4)
            ),
            Err(ApplyError::EmptyName)
        );
    }

    #[test]
    fn delete_list_removes_entries() {
        let (mut s, list, item) = setup();
        s.apply(
            &Op::AddEntry {
                id: EntryId::new(),
                list,
                item,
                quantity: None,
                note: String::new(),
            },
            Timestamp(3),
        )
        .unwrap();
        s.apply(&Op::DeleteList { id: list }, Timestamp(4)).unwrap();
        assert!(s.entries.is_empty());
    }
}
