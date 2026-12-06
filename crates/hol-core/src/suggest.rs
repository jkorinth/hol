// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Suggestions for new items, learned from the household's own items.

use std::collections::HashMap;

use crate::id::{CategoryId, ItemId};
use crate::search::fold;
use crate::state::State;

/// Length of the common suffix, in characters. German compounds put the
/// meaning at the end: "Hafermilch" and "Vollmilch" are both "Milch".
fn common_suffix(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// How similar two folded names are, for category voting.
fn similarity(a: &str, b: &str) -> usize {
    if a == b {
        return 100;
    }
    let shorter = a.chars().count().min(b.chars().count());
    if shorter >= 4 && (a.contains(b) || b.contains(a)) {
        return 40 + shorter;
    }
    let shared_word = a
        .split_whitespace()
        .any(|w| w.chars().count() >= 4 && b.split_whitespace().any(|v| v == w));
    if shared_word {
        return 30;
    }
    let suffix = common_suffix(a, b);
    if suffix >= 4 { 5 * suffix } else { 0 }
}

/// The most likely category for a new item called `name`, based on the
/// categories of similarly named items.
#[must_use]
pub fn category(state: &State, name: &str) -> Option<CategoryId> {
    let name = fold(name.trim());
    if name.is_empty() {
        return None;
    }
    let mut votes: HashMap<CategoryId, usize> = HashMap::new();
    for item in state.items.values() {
        let Some(cat) = item.category.filter(|c| state.categories.contains_key(c)) else {
            continue;
        };
        let s = similarity(&name, &fold(&item.name));
        if s > 0 {
            *votes.entry(cat).or_default() += s;
        }
    }
    votes
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(cat, _)| cat)
}

/// The item with this barcode, if any.
#[must_use]
pub fn item_by_barcode(state: &State, barcode: &str) -> Option<ItemId> {
    state
        .items
        .values()
        .find(|i| i.barcode.as_deref() == Some(barcode))
        .map(|i| i.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CategoryOp, ItemOp, Op, Timestamp};

    fn state(items: &[(&str, &str)]) -> (State, HashMap<String, CategoryId>) {
        let mut s = State::default();
        let mut cats = HashMap::new();
        for (item, cat) in items {
            let c = *cats.entry((*cat).to_owned()).or_insert_with(|| {
                let id = CategoryId::new();
                s.apply(
                    &CategoryOp::Create {
                        id,
                        name: (*cat).into(),
                    }
                    .into(),
                    Timestamp(0),
                )
                .unwrap();
                id
            });
            s.apply(
                &Op::from(ItemOp::Create {
                    id: ItemId::new(),
                    name: (*item).into(),
                    category: Some(c),
                }),
                Timestamp(0),
            )
            .unwrap();
        }
        (s, cats)
    }

    #[test]
    fn learns_from_similar_names() {
        let (s, cats) = state(&[
            ("Vollmilch", "Kühlregal"),
            ("Joghurt", "Kühlregal"),
            ("Äpfel", "Obst"),
            ("Bananen", "Obst"),
            ("Erbsen", "Tiefkühl"),
            ("Tomaten passiert", "Konserven"),
        ]);
        assert_eq!(category(&s, "Hafermilch"), Some(cats["Kühlregal"]));
        assert_eq!(category(&s, "Äpfel"), Some(cats["Obst"]));
        assert_eq!(category(&s, "Bio-Äpfel"), Some(cats["Obst"]));
        assert_eq!(category(&s, "Tomaten stückig"), Some(cats["Konserven"]));
        assert_eq!(category(&s, "Kaffee"), None);
        assert_eq!(category(&s, " "), None);
    }
}
