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
    Searching,
    Results(Vec<Candidate>, Vec<api::SourceStatus>),
    Importing,
}

#[component]
pub fn ImageSearch(item: ItemId, name: String, open: RwSignal<bool>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let query = RwSignal::new(name);
    let phase = RwSignal::new(Phase::Idle);
    let close = move || open.set(false);

    let search = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() {
            return;
        }
        phase.set(Phase::Searching);
        spawn_local(async move {
            match api::search_images(&q, t.lang).await {
                Ok(r) => phase.set(Phase::Results(r.candidates, r.sources)),
                Err(e) => {
                    sync.error.set(Some(match e {
                        api::ApiError::Server(m) => m,
                        _ => t.no_results.into(),
                    }));
                    phase.set(Phase::Idle);
                }
            }
        });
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
                    Phase::Searching | Phase::Importing => {
                        Some(view! { <p class="muted">{t.searching}</p> }.into_any())
                    }
                    Phase::Results(candidates, sources) => {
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
                                {(empty && all_answered)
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
