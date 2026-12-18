// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::cmp::Reverse;

use serde::{Deserialize, Serialize};

use crate::id::{CategoryId, EntryId, ListId, StoreId};
use crate::state::State;

/// A list as shown while shopping.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListView {
    /// Open entries grouped by category, in store walking order.
    /// `None` collects uncategorized items and always comes last.
    pub open: Vec<(Option<CategoryId>, Vec<EntryId>)>,
    /// Checked entries, most recently checked first.
    pub done: Vec<EntryId>,
    /// Open entries left out because their item prefers another store.
    pub hidden: usize,
}

/// Builds the shopping view of `list`, ordered for `store`.
///
/// Categories the store does not order follow the ordered ones, sorted by
/// name. Entries within a category are sorted by item name. With
/// `only_store`, open entries whose item prefers another store are left out;
/// items without a preferred store show at every store.
#[must_use]
pub fn list_view(
    state: &State,
    list: ListId,
    store: Option<StoreId>,
    only_store: bool,
) -> ListView {
    let order: &[CategoryId] = store
        .and_then(|s| state.stores.get(&s))
        .map_or(&[], |s| s.category_order.as_slice());

    let category_key = |c: Option<CategoryId>| {
        let name = c
            .and_then(|c| state.categories.get(&c))
            .map(|c| c.name.to_lowercase());
        match c {
            None => (2, usize::MAX, String::new()),
            Some(c) => match order.iter().position(|o| *o == c) {
                Some(pos) => (0, pos, String::new()),
                None => (1, 0, name.unwrap_or_default()),
            },
        }
    };
    let item_name = |e: EntryId| {
        state
            .entries
            .get(&e)
            .and_then(|e| state.items.get(&e.item))
            .map(|i| i.name.to_lowercase())
            .unwrap_or_default()
    };

    let mut view = ListView::default();
    let mut done = Vec::new();
    for e in state.entries.values().filter(|e| e.list == list) {
        if let Some(at) = e.checked_at {
            done.push((at, e.id));
            continue;
        }
        let item = state.items.get(&e.item);
        let preferred = item.and_then(|i| i.store);
        if only_store && store.is_some() && preferred.is_some() && preferred != store {
            view.hidden += 1;
            continue;
        }
        let cat = item
            .and_then(|i| i.category)
            .filter(|c| state.categories.contains_key(c));
        match view.open.iter_mut().find(|(c, _)| *c == cat) {
            Some((_, v)) => v.push(e.id),
            None => view.open.push((cat, vec![e.id])),
        }
    }

    view.open.sort_by_cached_key(|(c, _)| category_key(*c));
    for (_, entries) in &mut view.open {
        entries.sort_by_cached_key(|e| (item_name(*e), *e));
    }
    done.sort_by_key(|(at, id)| Reverse((*at, *id)));
    view.done = done.into_iter().map(|(_, id)| id).collect();
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CategoryOp, EntryOp, ItemId, ItemOp, ListOp, Op, StoreOp, Timestamp};

    struct Fixture {
        state: State,
        list: ListId,
        fruit: CategoryId,
        frozen: CategoryId,
        cans: CategoryId,
        t: i64,
    }

    impl Fixture {
        fn new() -> Self {
            let mut f = Self {
                state: State::default(),
                list: ListId::new(),
                fruit: CategoryId::new(),
                frozen: CategoryId::new(),
                cans: CategoryId::new(),
                t: 0,
            };
            f.op(ListOp::Create {
                id: f.list,
                name: "Weekly".into(),
            });
            f.op(CategoryOp::Create {
                id: f.fruit,
                name: "Fruit".into(),
            });
            f.op(CategoryOp::Create {
                id: f.frozen,
                name: "Frozen".into(),
            });
            f.op(CategoryOp::Create {
                id: f.cans,
                name: "Canned".into(),
            });
            f
        }

        fn op(&mut self, op: impl Into<Op>) {
            self.t += 1;
            self.state.apply(&op.into(), Timestamp(self.t)).unwrap();
        }

        fn add(&mut self, name: &str, category: Option<CategoryId>) -> EntryId {
            let item = ItemId::new();
            let entry = EntryId::new();
            self.op(ItemOp::Create {
                id: item,
                name: name.into(),
                category,
            });
            self.op(EntryOp::Add {
                id: entry,
                list: self.list,
                item,
                quantity: None,
                note: String::new(),
            });
            entry
        }
    }

    #[test]
    fn groups_follow_store_order() {
        let mut f = Fixture::new();
        let peas = f.add("Peas", Some(f.frozen));
        let apples = f.add("apples", Some(f.fruit));
        let bananas = f.add("Bananas", Some(f.fruit));
        let beans = f.add("Beans", Some(f.cans));
        let misc = f.add("Batteries", None);

        let store = StoreId::new();
        f.op(StoreOp::Create {
            id: store,
            name: "Corner shop".into(),
        });
        f.op(StoreOp::SetCategoryOrder {
            id: store,
            order: vec![f.frozen, f.fruit],
        });

        let v = list_view(&f.state, f.list, Some(store), false);
        assert_eq!(
            v.open,
            vec![
                (Some(f.frozen), vec![peas]),
                (Some(f.fruit), vec![apples, bananas]),
                (Some(f.cans), vec![beans]),
                (None, vec![misc]),
            ]
        );

        // Without a store, categories are sorted by name.
        let v = list_view(&f.state, f.list, None, false);
        let cats: Vec<_> = v.open.iter().map(|(c, _)| *c).collect();
        assert_eq!(
            cats,
            vec![Some(f.cans), Some(f.frozen), Some(f.fruit), None]
        );
    }

    #[test]
    fn only_store_hides_items_for_other_stores() {
        let mut f = Fixture::new();
        let (here, there) = (StoreId::new(), StoreId::new());
        for id in [here, there] {
            f.op(StoreOp::Create {
                id,
                name: "Store".into(),
            });
        }
        let mut add_for = |name: &str, store: Option<StoreId>| {
            let e = f.add(name, None);
            let item = f.state.entries[&e].item;
            f.op(ItemOp::SetStore { id: item, store });
            e
        };
        let mine = add_for("Mine", Some(here));
        let anywhere = add_for("Anywhere", None);
        add_for("Theirs", Some(there));

        let v = list_view(&f.state, f.list, Some(here), true);
        assert_eq!(v.open, vec![(None, vec![anywhere, mine])]);
        assert_eq!(v.hidden, 1);
        // Without a store or without the filter, nothing is hidden.
        assert_eq!(list_view(&f.state, f.list, None, true).hidden, 0);
        assert_eq!(list_view(&f.state, f.list, Some(here), false).hidden, 0);
    }

    #[test]
    fn done_is_most_recent_first() {
        let mut f = Fixture::new();
        let a = f.add("A", None);
        let b = f.add("B", None);
        f.op(EntryOp::Check { id: a });
        f.op(EntryOp::Check { id: b });
        let v = list_view(&f.state, f.list, None, false);
        assert_eq!(v.done, vec![b, a]);
        assert!(v.open.is_empty());
    }
}
