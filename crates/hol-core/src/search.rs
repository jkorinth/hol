// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fuzzy item search for the main input field.

use crate::id::ItemId;
use crate::state::State;

/// Lowercases and folds accents, so "Äpfel" matches "apfel".
#[must_use]
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' => out.push('a'),
            'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' => out.push('o'),
            'ü' | 'ù' | 'ú' | 'û' => out.push('u'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'ç' => out.push('c'),
            'ñ' => out.push('n'),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

/// Optimal string alignment distance, bounded: returns `max + 1` early.
fn distance(a: &[char], b: &[char], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev2 = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cur[j] = cur[j].min(prev2[j - 2] + 1);
            }
        }
        if cur.iter().min().copied().unwrap_or(0) > max {
            return max + 1;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Scores how well `query` (folded) matches `name` (folded). Higher is
/// better; `None` means no match.
#[must_use]
pub fn score(query: &str, name: &str) -> Option<i64> {
    let len = |s: &str| i64::try_from(s.chars().count()).unwrap_or(i64::MAX);
    if name == query {
        return Some(1000);
    }
    if name.starts_with(query) {
        return Some(900 - len(name));
    }
    if name.split_whitespace().any(|w| w.starts_with(query)) {
        return Some(800 - len(name));
    }
    if let Some(pos) = name.find(query) {
        return Some(700 - i64::try_from(pos).unwrap_or(0) - len(name));
    }
    let q: Vec<char> = query.chars().collect();
    if q.len() >= 4 {
        let max = if q.len() >= 8 { 2 } else { 1 };
        for word in name.split_whitespace() {
            let w: Vec<char> = word.chars().collect();
            // Compare against the word and against its prefix of query length,
            // so typos are found while still typing.
            let prefix = &w[..w.len().min(q.len())];
            let d = distance(&q, &w, max).min(distance(&q, prefix, max));
            if d <= max {
                return Some(500 - 100 * i64::try_from(d).unwrap_or(0) - len(name));
            }
        }
    }
    // All query characters in order, e.g. "tmt" for "tomate".
    let mut chars = name.chars();
    if q.len() >= 2 && q.iter().all(|c| chars.any(|n| n == *c)) {
        return Some(100 - len(name));
    }
    None
}

/// Items matching `query`, best first, at most `limit`.
#[must_use]
pub fn search(state: &State, query: &str, limit: usize) -> Vec<ItemId> {
    let query = fold(query.trim());
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(i64, String, ItemId)> = state
        .items
        .values()
        .filter_map(|item| {
            let name = fold(&item.name);
            score(&query, &name).map(|s| (s, name, item.id))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    hits.into_iter().take(limit).map(|(_, _, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ItemOp, Timestamp};

    fn state(names: &[&str]) -> State {
        let mut s = State::default();
        for name in names {
            s.apply(
                &ItemOp::Create {
                    id: ItemId::new(),
                    name: (*name).into(),
                    category: None,
                }
                .into(),
                Timestamp(0),
            )
            .unwrap();
        }
        s
    }

    fn names(s: &State, q: &str) -> Vec<String> {
        search(s, q, 10)
            .into_iter()
            .map(|id| s.items[&id].name.clone())
            .collect()
    }

    #[test]
    fn ranking() {
        let s = state(&["Milch", "Hafermilch", "Milchreis", "Butter", "Kaffee"]);
        assert_eq!(names(&s, "milch"), ["Milch", "Milchreis", "Hafermilch"]);
        assert_eq!(names(&s, "MIL")[0], "Milch");
        assert!(names(&s, "xyz").is_empty());
        assert!(names(&s, "  ").is_empty());
    }

    #[test]
    fn accents_typos_and_abbreviations() {
        let s = state(&["Äpfel", "Tomaten", "Spaghetti"]);
        assert_eq!(names(&s, "apfel"), ["Äpfel"]);
        assert_eq!(names(&s, "tomtaen"), ["Tomaten"]);
        assert_eq!(names(&s, "spagetti"), ["Spaghetti"]);
        assert_eq!(names(&s, "spag"), ["Spaghetti"]);
        assert_eq!(names(&s, "tmt"), ["Tomaten"]);
    }

    #[test]
    fn folding() {
        assert_eq!(fold("Straße Ölé"), "strasse ole");
    }
}
