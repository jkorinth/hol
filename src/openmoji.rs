// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! `OpenMoji` graphics for groceries, bundled with hol (CC BY-SA 4.0). They
//! need no network and answer at once, so they serve as a fallback when the
//! external sources find nothing.
//!
//! `assets/openmoji/update.py` selects the graphics and their German and
//! English keywords.

use std::sync::LazyLock;

use hol_core::search::{fold, score};
use serde::Deserialize;

use crate::images::Source;

mod svgs {
    include!(concat!(env!("OUT_DIR"), "/openmoji.rs"));
}

const INDEX: &str = include_str!("../assets/openmoji/index.json");

/// Results per search.
const HITS: usize = 4;
/// Size graphics are rendered at.
const RENDER_DIM: u32 = 512;

#[derive(Debug, Deserialize)]
struct Names {
    en: String,
    de: String,
}

#[derive(Debug, Deserialize)]
struct Keywords {
    en: Vec<String>,
    de: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Emoji {
    pub hexcode: String,
    name: Names,
    author: String,
    keywords: Keywords,
}

impl Emoji {
    #[must_use]
    pub fn name(&self, lang: &str) -> &str {
        if lang == "de" {
            &self.name.de
        } else {
            &self.name.en
        }
    }

    fn svg(&self) -> Option<&'static [u8]> {
        svgs::SVGS
            .binary_search_by(|(h, _)| (*h).cmp(self.hexcode.as_str()))
            .ok()
            .map(|i| svgs::SVGS[i].1)
    }

    /// Where to credit the graphic.
    #[must_use]
    pub fn source(&self) -> Source {
        Source {
            source: "OpenMoji".into(),
            author: Some(format!("{} / OpenMoji", self.author)),
            license: Some("CC BY-SA 4.0".into()),
            license_url: Some("https://creativecommons.org/licenses/by-sa/4.0/".into()),
            url: Some(format!(
                "https://openmoji.org/library/emoji-{}/",
                self.hexcode
            )),
            restrictions: Vec::new(),
        }
    }

    /// The graphic as a PNG with transparent background.
    #[must_use]
    pub fn png(&self) -> Option<Vec<u8>> {
        render(self.svg()?, RENDER_DIM)
    }
}

static EMOJIS: LazyLock<Vec<Emoji>> =
    LazyLock::new(|| serde_json::from_str(INDEX).expect("assets/openmoji/index.json is valid"));

/// All bundled graphics.
#[must_use]
pub fn all() -> &'static [Emoji] {
    &EMOJIS
}

/// The graphic with `hexcode`.
#[must_use]
pub fn get(hexcode: &str) -> Option<&'static Emoji> {
    EMOJIS.iter().find(|e| e.hexcode == hexcode)
}

/// Graphics matching `query`, best first. Names count more than keywords,
/// keywords in `lang` more than in other languages.
#[must_use]
pub fn search(query: &str, lang: &str) -> Vec<&'static Emoji> {
    let q = fold(query.trim());
    if q.is_empty() {
        return Vec::new();
    }
    // Short words ("Ei") match only whole keywords.
    let short = q.chars().count() < 3;
    let best = |words: &[String], weight: i64| {
        words
            .iter()
            .filter_map(|w| {
                let w = fold(w);
                if short {
                    (w == q).then_some(1000)
                } else {
                    score(&q, &w)
                }
            })
            .max()
            .map(|s| s * weight)
    };
    let mut hits: Vec<(i64, &Emoji)> = EMOJIS
        .iter()
        .filter_map(|e| {
            let (own, other) = if lang == "de" {
                (&e.keywords.de, &e.keywords.en)
            } else {
                (&e.keywords.en, &e.keywords.de)
            };
            let names = [e.name.de.clone(), e.name.en.clone()];
            let s = [
                best(&names, 4),
                best(own.get(..1).unwrap_or_default(), 4),
                best(own, 2),
                best(other, 1),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((s, e))
        })
        .collect();
    hits.sort_by_key(|(s, e)| (std::cmp::Reverse(*s), e.hexcode.clone()));
    hits.into_iter().take(HITS).map(|(_, e)| e).collect()
}

/// Renders a bundled SVG into a square PNG of `dim` pixels.
fn render(svg: &[u8], dim: u32) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    // The graphics are bundled and trusted; still, never let them read
    // files.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    #[allow(clippy::cast_precision_loss)]
    let scale = dim as f32 / size.width().max(size.height());
    let mut pixmap = tiny_skia::Pixmap::new(dim, dim)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_has_a_graphic() {
        assert!(all().len() > 100);
        for e in all() {
            assert!(e.svg().is_some(), "{}", e.hexcode);
        }
    }

    #[test]
    fn finds_by_german_and_english_words() {
        let first = |q, lang| search(q, lang).first().map(|e| e.hexcode.as_str());
        assert_eq!(first("Karotte", "de"), Some("1F955"));
        assert_eq!(first("Möhren", "de"), Some("1F955"));
        assert_eq!(first("Bananen", "de"), Some("1F34C"));
        assert_eq!(first("banana", "en"), Some("1F34C"));
        assert_eq!(first("Kaffeebohnen", "de"), Some("E0C6"));
        assert!(search("xyzzy", "de").is_empty());
        assert_eq!(first("Ei", "de"), Some("1F95A"));
        assert!(search("E", "de").is_empty());
    }

    #[test]
    fn renders_png() {
        let png = get("1F955").unwrap().png().unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (RENDER_DIM, RENDER_DIM));
    }
}
