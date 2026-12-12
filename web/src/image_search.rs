// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finding an image for an existing item. Previews and imports go through
//! the hol server, so the page never loads anything from a third party.

use hol_core::{ItemId, ItemOp};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::{self, Candidate};
use crate::i18n::texts;
use crate::use_sync;

#[derive(Clone, PartialEq)]
enum Phase {
    Idle,
    /// Results so far, statuses so far, requests still running.
    Results(Vec<Candidate>, Vec<api::SourceStatus>, u8),
    Importing,
}

/// Display order: encyclopedia images, products, other Commons files.
fn rank(source: &str) -> u8 {
    match source {
        "Wikipedia" => 0,
        "Open Food Facts" => 1,
        _ => 2,
    }
}

/// Requests per search, one per group of sources, so a slow source does not
/// hold back the others.
const GROUPS: [(&str, &str); 2] = [
    ("wikimedia", "Wikipedia / Wikimedia Commons"),
    ("products", "Open Food Facts"),
];

#[component]
pub fn ImageSearch(item: ItemId, name: String, open: RwSignal<bool>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let query = RwSignal::new(name);
    let phase = RwSignal::new(Phase::Idle);
    let generation = RwSignal::new(0u32);
    let close = move || open.set(false);

    let search = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() {
            return;
        }
        generation.update(|g| *g += 1);
        let this = generation.get_untracked();
        #[allow(clippy::cast_possible_truncation)]
        phase.set(Phase::Results(Vec::new(), Vec::new(), GROUPS.len() as u8));
        for (group, label) in GROUPS {
            let q = q.clone();
            spawn_local(async move {
                let result = api::search_images(&q, t.lang, group).await;
                // A newer search replaced this one.
                if generation.get_untracked() != this {
                    return;
                }
                phase.update(|p| {
                    let Phase::Results(candidates, sources, pending) = p else {
                        return;
                    };
                    *pending -= 1;
                    match result {
                        Ok(r) => {
                            candidates.extend(r.candidates);
                            candidates.sort_by_key(|c| rank(&c.source));
                            sources.extend(r.sources);
                        }
                        Err(_) => sources.push(api::SourceStatus {
                            source: label.into(),
                            status: "failed".into(),
                        }),
                    }
                });
            });
        }
    };
    // Search right away with the item's name.
    search();

    let pick = move |token: String| {
        phase.set(Phase::Importing);
        spawn_local(async move {
            match api::import_candidate(&token, t.lang).await {
                Ok(imported) => {
                    sync.apply(ItemOp::SetImage {
                        id: item,
                        image: Some(imported.id),
                    });
                    // Product images also tell us barcode and details, if
                    // the item has none yet.
                    let current = sync.replica.with_untracked(|r| {
                        r.view()
                            .items
                            .get(&item)
                            .map(|i| (i.barcode.is_none(), i.details.is_empty()))
                    });
                    if let Some((no_barcode, no_details)) = current {
                        if let (true, Some(b)) = (no_barcode, imported.barcode) {
                            sync.apply(ItemOp::SetBarcode {
                                id: item,
                                barcode: Some(b),
                            });
                        }
                        if let (true, Some(d)) = (no_details, imported.details) {
                            sync.apply(ItemOp::SetDetails {
                                id: item,
                                details: d,
                            });
                        }
                    }
                    close();
                }
                Err(e) => {
                    sync.error.set(Some(match e {
                        api::ApiError::Server(m) => m,
                        _ => t.upload_failed.into(),
                    }));
                    search();
                }
            }
        });
    };

    view! {
        <div class="overlay" on:click=move |_| close()>
            <div class="dialog image-search" on:click=|ev| ev.stop_propagation()>
                <h2>{t.search_image}</h2>
                <form
                    class="add-named"
                    on:submit=move |ev| {
                        ev.prevent_default();
                        search();
                    }
                >
                    <input type="search" aria-label=t.search_image bind:value=query />
                    <button type="submit">{t.look_up}</button>
                </form>
                {move || match phase.get() {
                    Phase::Idle => None,
                    Phase::Importing => {
                        Some(view! { <p class="muted">{t.searching}</p> }.into_any())
                    }
                    Phase::Results(candidates, sources, pending) => {
                        let empty = candidates.is_empty();
                        // Say which sources did not answer, so an empty result
                        // is not mistaken for "nothing exists".
                        let problems: Vec<String> = sources
                            .iter()
                            .filter_map(|s| match s.status.as_str() {
                                "busy" => Some(format!("{}: {}", s.source, t.source_busy)),
                                "failed" => Some(format!("{}: {}", s.source, t.source_failed)),
                                _ => None,
                            })
                            .collect();
                        let all_answered = problems.is_empty();
                        Some(
                            view! {
                                {problems
                                    .into_iter()
                                    .map(|p| view! { <p class="muted source-status">{p}</p> })
                                    .collect_view()}
                                {(pending > 0)
                                    .then(|| view! { <p class="muted">{t.searching}</p> })}
                                {(empty && all_answered && pending == 0)
                                    .then(|| view! { <p class="muted">{t.no_results}</p> })}
                                <ul class="candidates">
                                    {candidates
                                        .into_iter()
                                        .map(|c| {
                                            let token = c.token.clone();
                                            view! {
                                                <li>
                                                    <button on:click=move |_| pick(token.clone())>
                                                        <img
                                                            src=api::candidate_thumb_url(&c.token)
                                                            alt=""
                                                            loading="lazy"
                                                        />
                                                        <span class="title">{c.title}</span>
                                                        <span class="sub">
                                                            {c.subtitle.unwrap_or_default()}
                                                        </span>
                                                        <span class="source">{c.source}</span>
                                                    </button>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any(),
                        )
                    }
                }}
                <div class="actions">
                    <button on:click=move |_| close()>{t.cancel}</button>
                </div>
            </div>
        </div>
    }
}
