// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dialog to edit an entry and its item. Fields are committed on change, so
//! typing does not produce an op per keystroke.

use hol_core::search::fold;
use hol_core::{CategoryId, EntryId, EntryOp, ItemOp, Quantity, StoreId, Unit};
use leptos::prelude::*;
use leptos::task::spawn_local;
use web_sys::HtmlInputElement;

use crate::i18n::texts;
use crate::{api, use_sync, util};

#[derive(Clone, PartialEq)]
struct Data {
    item: hol_core::Item,
    entry: hol_core::Entry,
    categories: Vec<(CategoryId, String)>,
    stores: Vec<(StoreId, String)>,
}

fn parse_unit(s: &str) -> Unit {
    texts()
        .units
        .iter()
        .find(|(label, _)| *label == s)
        .map_or(Unit::Piece, |(_, u)| *u)
}

#[component]
pub fn EntryEditor(id: EntryId, editing: RwSignal<Option<EntryId>>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let data = Memo::new(move |_| {
        sync.replica.with(|r| {
            let state = r.view();
            let entry = state.entries.get(&state.resolve_entry(id))?.clone();
            let item = state.items.get(&entry.item)?.clone();
            let mut categories: Vec<_> = state
                .categories
                .values()
                .map(|c| (c.id, c.name.clone()))
                .collect();
            categories.sort_by_key(|(_, n)| fold(n));
            let mut stores: Vec<_> = state
                .stores
                .values()
                .map(|s| (s.id, s.name.clone()))
                .collect();
            stores.sort_by_key(|(_, n)| fold(n));
            Some(Data {
                item,
                entry,
                categories,
                stores,
            })
        })
    });
    // Close when the entry disappears, e.g. removed on another device.
    Effect::new(move || {
        if data.with(Option::is_none) {
            editing.set(None);
        }
    });
    let close = move || editing.set(None);

    let amount = RwSignal::new(String::new());
    let unit = RwSignal::new(t.units[0].0.to_owned());
    Effect::new(move || {
        if let Some(q) = data.with_untracked(|d| d.as_ref().and_then(|d| d.entry.quantity)) {
            amount.set(util::amount(q.amount));
            unit.set(crate::i18n::unit_label(t, q.unit).to_owned());
        }
    });
    let commit_quantity = move || {
        let Some(d) = data.get_untracked() else {
            return;
        };
        let text = amount.get_untracked().replace(',', ".");
        let quantity = text.trim().parse::<f64>().ok().map(|a| Quantity {
            amount: a,
            unit: parse_unit(&unit.get_untracked()),
        });
        if quantity != d.entry.quantity {
            sync.apply(EntryOp::SetQuantity {
                id: d.entry.id,
                quantity,
            });
        }
    };

    let uploading = RwSignal::new(false);
    let searching = RwSignal::new(false);

    // Attribution for imported images.
    let credit = RwSignal::new(None::<api::Source>);
    Effect::new(move || {
        let image = data.with(|d| d.as_ref().and_then(|d| d.item.image));
        credit.set(None);
        if let Some(id) = image {
            spawn_local(async move {
                if let Ok(source) = api::image_source(id).await {
                    credit.set(source);
                }
            });
        }
    });

    let editor = move || {
        let d = data.get()?;
        let item_id = d.item.id;
        let entry_id = d.entry.id;
        let current_cat = d.item.category;
        let current_store = d.item.store;
        let image = d.item.image;
        let on_file = move |ev: leptos::ev::Event| {
            let input: HtmlInputElement = event_target(&ev);
            let Some(file) = input.files().and_then(|f| f.get(0)) else {
                return;
            };
            input.set_value("");
            uploading.set(true);
            spawn_local(async move {
                match api::upload_image(file).await {
                    Ok(id) => sync.apply(ItemOp::SetImage {
                        id: item_id,
                        image: Some(id),
                    }),
                    Err(api::ApiError::Server(msg)) => sync.error.set(Some(msg)),
                    Err(_) => sync.error.set(Some(t.upload_failed.into())),
                }
                uploading.set(false);
            });
        };
        Some(view! {
            <div class="overlay" on:click=move |_| close()>
                <div class="dialog" on:click=|ev| ev.stop_propagation()>
                    <div class="photo">
                        {image.map(|id| view! { <img src=api::image_url(id) alt="" /> })}
                        <div class="photo-actions">
                            <label class="button">
                                {move || if uploading.get() { t.uploading } else { t.photo }}
                                <input
                                    type="file"
                                    accept="image/jpeg,image/png,image/webp"
                                    class="hidden"
                                    on:change=on_file
                                />
                            </label>
                            <button on:click=move |_| searching.set(true)>{t.search_image}</button>
                            {image
                                .is_some()
                                .then(|| {
                                    view! {
                                        <button on:click=move |_| {
                                            sync.apply(ItemOp::SetImage {
                                                id: item_id,
                                                image: None,
                                            });
                                        }>{t.remove_photo}</button>
                                    }
                                })}
                        </div>
                    </div>
                    {move || credit.get().map(|c| view! { <Credit source=c /> })}
                    <label>
                        {t.name}
                        <input
                            type="text"
                            prop:value=d.item.name.clone()
                            on:change=move |ev| {
                                sync.apply(ItemOp::SetName {
                                    id: item_id,
                                    name: event_target_value(&ev),
                                });
                            }
                        />
                    </label>
                    <label>
                        {t.category}
                        <select on:change=move |ev| {
                            let category = util::parse_id(&event_target_value(&ev)).map(CategoryId);
                            sync.apply(ItemOp::SetCategory {
                                id: item_id,
                                category,
                            });
                        }>
                            <option value="" selected=current_cat.is_none()>
                                {t.none}
                            </option>
                            {d
                                .categories
                                .iter()
                                .map(|(id, name)| {
                                    view! {
                                        <option value=id.to_string() selected=current_cat == Some(*id)>
                                            {name.clone()}
                                        </option>
                                    }
                                })
                                .collect_view()}
                        </select>
                    </label>
                    <label>
                        {t.preferred_store}
                        <select on:change=move |ev| {
                            let store = util::parse_id(&event_target_value(&ev)).map(StoreId);
                            sync.apply(ItemOp::SetStore {
                                id: item_id,
                                store,
                            });
                        }>
                            <option value="" selected=current_store.is_none()>
                                {t.no_store}
                            </option>
                            {d
                                .stores
                                .iter()
                                .map(|(id, name)| {
                                    view! {
                                        <option value=id.to_string() selected=current_store == Some(*id)>
                                            {name.clone()}
                                        </option>
                                    }
                                })
                                .collect_view()}
                        </select>
                    </label>
                    <div class="row">
                        <label class="grow">
                            {t.quantity}
                            <input
                                type="text"
                                inputmode="decimal"
                                bind:value=amount
                                on:change=move |_| commit_quantity()
                            />
                        </label>
                        <label>
                            " "
                            <select
                                on:change=move |ev| {
                                    unit.set(event_target_value(&ev));
                                    commit_quantity();
                                }
                            >
                                {t
                                    .units
                                    .iter()
                                    .map(|(label, _)| {
                                        view! {
                                            <option
                                                value=*label
                                                selected=move || unit.get() == *label
                                            >
                                                {*label}
                                            </option>
                                        }
                                    })
                                    .collect_view()}
                            </select>
                        </label>
                    </div>
                    <label>
                        {t.note}
                        <input
                            type="text"
                            prop:value=d.entry.note.clone()
                            on:change=move |ev| {
                                sync.apply(EntryOp::SetNote {
                                    id: entry_id,
                                    note: event_target_value(&ev),
                                });
                            }
                        />
                    </label>
                    <label>
                        {t.details}
                        <textarea
                            prop:value=d.item.details.clone()
                            on:change=move |ev| {
                                sync.apply(ItemOp::SetDetails {
                                    id: item_id,
                                    details: event_target_value(&ev),
                                });
                            }
                        ></textarea>
                    </label>
                    <div class="actions">
                        <button on:click=move |_| {
                            sync.apply(EntryOp::Remove { id: entry_id });
                            close();
                        }>{t.remove_from_list}</button>
                        <button
                            class="danger"
                            on:click=move |_| {
                                if util::confirm(t.confirm_delete) {
                                    sync.apply(ItemOp::Delete { id: item_id });
                                    close();
                                }
                            }
                        >
                            {t.delete_item}
                        </button>
                        <button class="primary" on:click=move |_| close()>
                            {t.close}
                        </button>
                    </div>
                </div>
            </div>
        })
    };

    let target =
        move || data.with_untracked(|d| d.as_ref().map(|d| (d.item.id, d.item.name.clone())));
    view! {
        {editor}
        {move || {
            searching
                .get()
                .then(target)
                .flatten()
                .map(|(item, name)| {
                    view! { <crate::image_search::ImageSearch item name open=searching /> }
                })
        }}
    }
}

/// "Image: Wikimedia Commons · Jane Doe · CC BY-SA 4.0", linking to the
/// original and the license.
#[component]
pub fn Credit(source: api::Source) -> impl IntoView {
    let t = texts();
    let link = |text: String, url: Option<String>| match url {
        Some(url) => view! {
            <a href=url target="_blank" rel="noopener noreferrer">
                {text}
            </a>
        }
        .into_any(),
        None => text.into_any(),
    };
    let trademarks = source
        .restrictions
        .iter()
        .any(|r| r == "trademarked" || r == "design");
    view! {
        <p class="credit">
            {t.image_credit}
            ": "
            {link(source.name, source.url)}
            {source.author.map(|a| format!(" · {a}"))}
            {source.license.map(|l| view! { " · " {link(l, source.license_url)} })}
            {trademarks.then(|| view! { <br /> {t.trademark_note} })}
        </p>
    }
}
