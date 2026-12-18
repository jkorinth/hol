// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ItemId, ListId, StoreId};
use crate::model::{Category, Entry, Item, List, Store, Timestamp};
use crate::op::{CategoryOp, EntryOp, ItemOp, ListOp, Op, StoreOp};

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
    /// Entry IDs that were merged into an existing entry by `EntryOp::Add`,
    /// mapped to that entry. Lets clients keep using the ID they generated.
    #[serde(default)]
    pub entry_aliases: BTreeMap<EntryId, EntryId>,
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

fn ensure_exists<K: Ord + std::fmt::Display, V>(
    map: &BTreeMap<K, V>,
    kind: &'static str,
    id: &K,
) -> Result<(), ApplyError> {
    if map.contains_key(id) {
        Ok(())
    } else {
        Err(ApplyError::NotFound(kind, id.to_string()))
    }
}

impl State {
    /// Applies `op` at server time `at`. On error the state is unchanged.
    pub fn apply(&mut self, op: &Op, at: Timestamp) -> Result<(), ApplyError> {
        match op {
            Op::Category(op) => self.apply_category(op),
            Op::Item(op) => self.apply_item(op),
            Op::List(op) => self.apply_list(op),
            Op::Entry(op) => self.apply_entry(op, at),
            Op::Store(op) => self.apply_store(op),
        }
    }

    /// Resolves an entry ID through [`State::entry_aliases`].
    #[must_use]
    pub fn resolve_entry(&self, id: EntryId) -> EntryId {
        self.entry_aliases.get(&id).copied().unwrap_or(id)
    }

    fn remove_entries(&mut self, keep: impl Fn(&Entry) -> bool) {
        self.entries.retain(|_, e| keep(e));
        let entries = &self.entries;
        self.entry_aliases
            .retain(|_, target| entries.contains_key(target));
    }

    fn ensure_category(&self, id: Option<&CategoryId>) -> Result<(), ApplyError> {
        id.map_or(Ok(()), |id| ensure_exists(&self.categories, "category", id))
    }

    fn apply_category(&mut self, op: &CategoryOp) -> Result<(), ApplyError> {
        match op {
            CategoryOp::Create { id, name: n } => {
                ensure_new(&self.categories, "category", id)?;
                let name = name(n)?;
                self.categories.insert(*id, Category { id: *id, name });
            }
            CategoryOp::Rename { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.categories, "category", id)?.name = name;
            }
            CategoryOp::Delete { id } => {
                ensure_exists(&self.categories, "category", id)?;
                self.categories.remove(id);
                for item in self.items.values_mut() {
                    if item.category == Some(*id) {
                        item.category = None;
                    }
                }
                for store in self.stores.values_mut() {
                    store.category_order.retain(|c| c != id);
                }
            }
        }
        Ok(())
    }

    fn apply_item(&mut self, op: &ItemOp) -> Result<(), ApplyError> {
        match op {
            ItemOp::Create {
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
                        store: None,
                    },
                );
            }
            ItemOp::SetName { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.items, "item", id)?.name = name;
            }
            ItemOp::SetDetails { id, details } => {
                get_mut(&mut self.items, "item", id)?.details = details.trim().to_owned();
            }
            ItemOp::SetCategory { id, category } => {
                self.ensure_category(category.as_ref())?;
                get_mut(&mut self.items, "item", id)?.category = *category;
            }
            ItemOp::SetImage { id, image } => {
                get_mut(&mut self.items, "item", id)?.image = *image;
            }
            ItemOp::SetBarcode { id, barcode } => {
                get_mut(&mut self.items, "item", id)?.barcode = barcode.clone();
            }
            ItemOp::SetStore { id, store } => {
                if let Some(s) = store {
                    ensure_exists(&self.stores, "store", s)?;
                }
                get_mut(&mut self.items, "item", id)?.store = *store;
            }
            ItemOp::Delete { id } => {
                ensure_exists(&self.items, "item", id)?;
                self.items.remove(id);
                self.remove_entries(|e| e.item != *id);
            }
        }
        Ok(())
    }

    fn apply_list(&mut self, op: &ListOp) -> Result<(), ApplyError> {
        match op {
            ListOp::Create { id, name: n } => {
                ensure_new(&self.lists, "list", id)?;
                let name = name(n)?;
                self.lists.insert(*id, List { id: *id, name });
            }
            ListOp::Rename { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.lists, "list", id)?.name = name;
            }
            ListOp::Delete { id } => {
                ensure_exists(&self.lists, "list", id)?;
                self.lists.remove(id);
                self.remove_entries(|e| e.list != *id);
            }
        }
        Ok(())
    }

    fn apply_entry(&mut self, op: &EntryOp, at: Timestamp) -> Result<(), ApplyError> {
        match op {
            EntryOp::Add {
                id,
                list,
                item,
                quantity,
                note,
            } => {
                ensure_exists(&self.lists, "list", list)?;
                ensure_exists(&self.items, "item", item)?;
                let note = note.trim();
                if let Some(existing) = self
                    .entries
                    .values_mut()
                    .find(|e| e.list == *list && e.item == *item)
                {
                    if *id != existing.id {
                        self.entry_aliases.insert(*id, existing.id);
                    }
                    existing.checked_at = None;
                    if quantity.is_some() {
                        existing.quantity = *quantity;
                    }
                    if !note.is_empty() {
                        note.clone_into(&mut existing.note);
                    }
                } else {
                    ensure_new(&self.entries, "entry", id)?;
                    ensure_new(&self.entry_aliases, "entry", id)?;
                    self.entries.insert(
                        *id,
                        Entry {
                            id: *id,
                            list: *list,
                            item: *item,
                            quantity: *quantity,
                            note: note.to_owned(),
                            checked_at: None,
                        },
                    );
                }
            }
            EntryOp::SetQuantity { id, quantity } => {
                let id = self.resolve_entry(*id);
                get_mut(&mut self.entries, "entry", &id)?.quantity = *quantity;
            }
            EntryOp::SetNote { id, note } => {
                let id = self.resolve_entry(*id);
                get_mut(&mut self.entries, "entry", &id)?.note = note.trim().to_owned();
            }
            EntryOp::Check { id } => {
                let id = self.resolve_entry(*id);
                get_mut(&mut self.entries, "entry", &id)?.checked_at = Some(at);
            }
            EntryOp::Uncheck { id } => {
                let id = self.resolve_entry(*id);
                get_mut(&mut self.entries, "entry", &id)?.checked_at = None;
            }
            EntryOp::Remove { id } => {
                let id = self.resolve_entry(*id);
                ensure_exists(&self.entries, "entry", &id)?;
                self.remove_entries(|e| e.id != id);
            }
        }
        Ok(())
    }

    fn apply_store(&mut self, op: &StoreOp) -> Result<(), ApplyError> {
        match op {
            StoreOp::Create { id, name: n } => {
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
            StoreOp::Rename { id, name: n } => {
                let name = name(n)?;
                get_mut(&mut self.stores, "store", id)?.name = name;
            }
            StoreOp::SetCategoryOrder { id, order } => {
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
            StoreOp::Delete { id } => {
                ensure_exists(&self.stores, "store", id)?;
                self.stores.remove(id);
                for item in self.items.values_mut() {
                    if item.store == Some(*id) {
                        item.store = None;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(list: ListId, item: ItemId) -> Op {
        EntryOp::Add {
            id: EntryId::new(),
            list,
            item,
            quantity: None,
            note: String::new(),
        }
        .into()
    }

    fn setup() -> (State, ListId, ItemId) {
        let mut s = State::default();
        let list = ListId::new();
        let item = ItemId::new();
        s.apply(
            &ListOp::Create {
                id: list,
                name: "Weekly".into(),
            }
            .into(),
            Timestamp(1),
        )
        .unwrap();
        s.apply(
            &ItemOp::Create {
                id: item,
                name: "Apples".into(),
                category: None,
            }
            .into(),
            Timestamp(2),
        )
        .unwrap();
        (s, list, item)
    }

    #[test]
    fn check_and_uncheck() {
        let (mut s, list, item) = setup();
        s.apply(&add(list, item), Timestamp(3)).unwrap();
        let e = *s.entries.keys().next().unwrap();
        s.apply(&EntryOp::Check { id: e }.into(), Timestamp(4))
            .unwrap();
        assert_eq!(s.entries[&e].checked_at, Some(Timestamp(4)));
        s.apply(&EntryOp::Uncheck { id: e }.into(), Timestamp(5))
            .unwrap();
        assert_eq!(s.entries[&e].checked_at, None);
    }

    #[test]
    fn add_existing_item_reopens_entry() {
        let (mut s, list, item) = setup();
        s.apply(&add(list, item), Timestamp(3)).unwrap();
        let e = *s.entries.keys().next().unwrap();
        s.apply(&EntryOp::Check { id: e }.into(), Timestamp(4))
            .unwrap();
        s.apply(
            &EntryOp::Add {
                id: EntryId::new(),
                list,
                item,
                quantity: None,
                note: "ripe".into(),
            }
            .into(),
            Timestamp(5),
        )
        .unwrap();
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[&e].checked_at, None);
        assert_eq!(s.entries[&e].note, "ripe");
    }

    #[test]
    fn merged_entry_id_stays_usable() {
        let (mut s, list, item) = setup();
        let first = EntryId::new();
        let second = EntryId::new();
        for id in [first, second] {
            s.apply(
                &EntryOp::Add {
                    id,
                    list,
                    item,
                    quantity: None,
                    note: String::new(),
                }
                .into(),
                Timestamp(3),
            )
            .unwrap();
        }
        assert_eq!(s.resolve_entry(second), first);
        s.apply(&EntryOp::Check { id: second }.into(), Timestamp(4))
            .unwrap();
        assert_eq!(s.entries[&first].checked_at, Some(Timestamp(4)));
        s.apply(&EntryOp::Remove { id: second }.into(), Timestamp(5))
            .unwrap();
        assert!(s.entries.is_empty());
        assert!(s.entry_aliases.is_empty());
    }

    #[test]
    fn delete_item_and_category_cascade() {
        let (mut s, list, item) = setup();
        let cat = CategoryId::new();
        let store = StoreId::new();
        for op in [
            Op::from(CategoryOp::Create {
                id: cat,
                name: "Fruit".into(),
            }),
            ItemOp::SetCategory {
                id: item,
                category: Some(cat),
            }
            .into(),
            StoreOp::Create {
                id: store,
                name: "Market".into(),
            }
            .into(),
            StoreOp::SetCategoryOrder {
                id: store,
                order: vec![cat],
            }
            .into(),
            add(list, item),
            CategoryOp::Delete { id: cat }.into(),
        ] {
            s.apply(&op, Timestamp(3)).unwrap();
        }
        assert_eq!(s.items[&item].category, None);
        assert!(s.stores[&store].category_order.is_empty());

        let gone = StoreId::new();
        let set_gone = ItemOp::SetStore {
            id: item,
            store: Some(gone),
        };
        assert!(s.apply(&set_gone.into(), Timestamp(3)).is_err());
        for op in [
            Op::from(ItemOp::SetStore {
                id: item,
                store: Some(store),
            }),
            StoreOp::Delete { id: store }.into(),
        ] {
            s.apply(&op, Timestamp(3)).unwrap();
        }
        assert_eq!(s.items[&item].store, None);

        s.apply(&ItemOp::Delete { id: item }.into(), Timestamp(4))
            .unwrap();
        assert!(s.items.is_empty());
        assert!(s.entries.is_empty());
    }

    #[test]
    fn same_item_on_two_lists() {
        let (mut s, list, item) = setup();
        let other = ListId::new();
        s.apply(
            &ListOp::Create {
                id: other,
                name: "Party".into(),
            }
            .into(),
            Timestamp(3),
        )
        .unwrap();
        for l in [list, other] {
            s.apply(&add(l, item), Timestamp(4)).unwrap();
        }
        assert_eq!(s.entries.len(), 2);
    }

    #[test]
    fn failed_op_leaves_state_unchanged() {
        let (mut s, list, _) = setup();
        let before = s.clone();
        let err = s
            .apply(&add(list, ItemId::new()), Timestamp(3))
            .unwrap_err();
        assert!(matches!(err, ApplyError::NotFound("item", _)));
        assert_eq!(s, before);
        assert_eq!(
            s.apply(
                &ListOp::Rename {
                    id: list,
                    name: "  ".into()
                }
                .into(),
                Timestamp(4)
            ),
            Err(ApplyError::EmptyName)
        );
    }

    #[test]
    fn delete_list_removes_entries() {
        let (mut s, list, item) = setup();
        s.apply(&add(list, item), Timestamp(3)).unwrap();
        s.apply(&ListOp::Delete { id: list }.into(), Timestamp(4))
            .unwrap();
        assert!(s.entries.is_empty());
    }
}
