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

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Ok(usize),
    Busy,
    Failed,
}

#[derive(Clone, PartialEq)]
enum Phase {
    Idle,
    /// Results so far and the state of each source.
    Results(Vec<Candidate>, Vec<(api::ImageSource, State)>),
    Importing,
}

/// Position of a source in the server's display order.
fn rank(sources: &[(api::ImageSource, State)], name: &str) -> usize {
    sources
        .iter()
        .position(|(s, _)| s.name == name)
        .unwrap_or(usize::MAX)
}

/// A source's site icon, or its initial if the icon is not available.
#[component]
fn SourceIcon(id: String, name: String) -> impl IntoView {
    let broken = RwSignal::new(false);
    let initial: String = name.chars().take(1).collect();
    view! {
        <Show
            when=move || !broken.get()
            fallback=move || view! { <span class="source-icon letter">{initial.clone()}</span> }
        >
            <img
                class="source-icon"
                src=api::source_icon_url(&id)
                alt=""
                on:error=move |_| broken.set(true)
            />
        </Show>
    }
}

#[component]
pub fn ImageSearch(item: ItemId, name: String, open: RwSignal<bool>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let query = RwSignal::new(name);
    let phase = RwSignal::new(Phase::Idle);
    let generation = RwSignal::new(0u32);
    let sources = RwSignal::new(None::<Vec<api::ImageSource>>);
    let close = move || open.set(false);

    // One request per source, so a slow source does not hold back the
    // others; each source's state is shown while the search runs.
    let search = move || {
        // Also called after an await, when the dialog may be gone.
        let Some(q) = query.try_get_untracked() else {
            return;
        };
        if q.trim().is_empty() {
            return;
        }
        let Some(this) = generation.try_update(|g| {
            *g += 1;
            *g
        }) else {
            return;
        };
        spawn_local(async move {
            let list = match sources.try_get_untracked().flatten() {
                Some(l) => l,
                None => match api::image_sources().await {
                    Ok(l) => {
                        sources.try_set(Some(l.clone()));
                        l
                    }
                    Err(e) => {
                        sync.error.set(Some(match e {
                            api::ApiError::Server(m) => m,
                            _ => t.no_results.into(),
                        }));
                        return;
                    }
                },
            };
            // The dialog may have closed (disposing its signals) or a newer
            // search replaced this one.
            if generation.try_get_untracked() != Some(this) {
                return;
            }
            phase.set(Phase::Results(
                Vec::new(),
                list.iter().map(|s| (s.clone(), State::Pending)).collect(),
            ));
            for source in list {
                let q = q.clone();
                spawn_local(async move {
                    let result = api::search_images(&q, t.lang, &source.id).await;
                    if generation.try_get_untracked() != Some(this) {
                        return;
                    }
                    phase.try_update(|p| {
                        let Phase::Results(candidates, states) = p else {
                            return;
                        };
                        let (state, found) = match result {
                            Ok(r) => {
                                let state = match r.sources.first().map(|s| s.status.as_str()) {
                                    Some("busy") => State::Busy,
                                    Some("failed") => State::Failed,
                                    _ => State::Ok(r.candidates.len()),
                                };
                                (state, r.candidates)
                            }
                            Err(_) => (State::Failed, Vec::new()),
                        };
                        if let Some((_, st)) = states.iter_mut().find(|(s, _)| s.id == source.id) {
                            *st = state;
                        }
                        // The same image from two sources: keep the better
                        // ranked one, whichever answered first.
                        for c in found {
                            match candidates.iter_mut().find(|x| x.key == c.key) {
                                Some(x) if rank(states, &c.source) < rank(states, &x.source) => {
                                    *x = c;
                                }
                                Some(_) => {}
                                None => candidates.push(c),
                            }
                        }
                        candidates.sort_by_key(|c| rank(states, &c.source));
                    });
                });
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
                    Phase::Importing => {
                        Some(view! { <p class="muted">{t.searching}</p> }.into_any())
                    }
                    Phase::Results(candidates, states) => {
                        let pending = states.iter().any(|(_, st)| *st == State::Pending);
                        let all_answered = states
                            .iter()
                            .all(|(_, st)| matches!(st, State::Ok(_)));
                        let empty = candidates.is_empty();
                        // Say which sources did not answer, so an empty result
                        // is not mistaken for "nothing exists".
                        let problems: Vec<String> = states
                            .iter()
                            .filter_map(|(s, st)| match st {
                                State::Busy => Some(format!("{}: {}", s.name, t.source_busy)),
                                State::Failed => Some(format!("{}: {}", s.name, t.source_failed)),
                                _ => None,
                            })
                            .collect();
                        let icon_of = {
                            let states = states.clone();
                            move |name: &str| {
                                states
                                    .iter()
                                    .find(|(s, _)| s.name == name)
                                    .map(|(s, _)| (s.id.clone(), s.name.clone()))
                            }
                        };
                        Some(
                            view! {
                                <ul class="source-states">
                                    {states
                                        .into_iter()
                                        .map(|(s, st)| {
                                            let (class, text, label) = match st {
                                                State::Pending => ("pending", String::new(), t.searching.to_owned()),
                                                State::Ok(n) => ("ok", n.to_string(), n.to_string()),
                                                State::Busy => ("busy", "!".into(), t.source_busy.to_owned()),
                                                State::Failed => ("failed", "×".into(), t.source_failed.to_owned()),
                                            };
                                            view! {
                                                <li
                                                    class=format!("source-state {class}")
                                                    title=format!("{}: {label}", s.name)
                                                    aria-label=format!("{}: {label}", s.name)
                                                >
                                                    <SourceIcon id=s.id.clone() name=s.name.clone() />
                                                    <span class="state">{text}</span>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                                {problems
                                    .into_iter()
                                    .map(|p| view! { <p class="muted source-status">{p}</p> })
                                    .collect_view()}
                                {(empty && all_answered && !pending)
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
                                                        <span class="source">
                                                            {icon_of(&c.source)
                                                                .map(|(id, name)| view! { <SourceIcon id name /> })}
                                                            {c.source.clone()}
                                                        </span>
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
