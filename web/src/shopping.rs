// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The main screen: list and store selection, the add bar and the one-tap
//! shopping list.

use hol_core::search::{fold, search};
use hol_core::{
    EntryId, EntryOp, ImageId, ItemId, ItemOp, ListId, ListOp, State, StoreId, list_view,
};
use leptos::prelude::*;

use crate::i18n::{texts, unit_label};
use crate::sync::{Status, Sync};
use crate::{api, editor, scanner, settings, use_sync, util};

const LIST_KEY: &str = "hol.list";
const STORE_KEY: &str = "hol.store";
const ONLY_STORE_KEY: &str = "hol.only_store";

#[component]
pub fn Main(#[prop(into)] on_logout: Callback<()>) -> impl IntoView {
    let sync = Sync::start();
    provide_context(sync);
    Effect::new(move || {
        if sync.logged_out.get() {
            on_logout.run(());
        }
    });

    let list = RwSignal::new(
        util::load(LIST_KEY)
            .and_then(|s| util::parse_id(&s))
            .map(ListId),
    );
    let store = RwSignal::new(
        util::load(STORE_KEY)
            .and_then(|s| util::parse_id(&s))
            .map(StoreId),
    );
    let only_store = RwSignal::new(util::load(ONLY_STORE_KEY).is_some());
    // Fall back to the first list when the selected one does not exist.
    Effect::new(move || {
        let lists = sync.replica.with(|r| sorted_lists(r.view()));
        let current = list.get();
        if current.is_none_or(|id| !lists.iter().any(|(l, _)| *l == id)) {
            let first = lists.first().map(|(id, _)| *id);
            // Only write on change; writing the same value would rerun this
            // effect forever.
            if first != current {
                list.set(first);
            }
        }
        let valid_store = store
            .get()
            .is_none_or(|id| sync.replica.with(|r| r.view().stores.contains_key(&id)));
        if !valid_store {
            store.set(None);
        }
    });
    Effect::new(move || util::store(LIST_KEY, list.get().map(|l| l.to_string()).as_deref()));
    Effect::new(move || util::store(STORE_KEY, store.get().map(|s| s.to_string()).as_deref()));
    Effect::new(move || util::store(ONLY_STORE_KEY, only_store.get().then_some("1")));

    let editing = RwSignal::new(None::<EntryId>);
    let show_settings = RwSignal::new(false);

    view! {
        <Header list store only_store show_settings />
        <StatusLine />
        {move || match list.get() {
            Some(id) => view! { <Shopping list=id store only_store editing /> }.into_any(),
            None => view! { <FirstList list /> }.into_any(),
        }}
        {move || editing.get().map(|id| view! { <editor::EntryEditor id editing /> })}
        <Show when=move || show_settings.get()>
            <settings::Settings open=show_settings on_logout />
        </Show>
    }
}

fn sorted_lists(state: &State) -> Vec<(ListId, String)> {
    let mut lists: Vec<_> = state
        .lists
        .values()
        .map(|l| (l.id, l.name.clone()))
        .collect();
    lists.sort_by_key(|(_, name)| fold(name));
    lists
}

fn sorted_stores(state: &State) -> Vec<(StoreId, String)> {
    let mut stores: Vec<_> = state
        .stores
        .values()
        .map(|s| (s.id, s.name.clone()))
        .collect();
    stores.sort_by_key(|(_, name)| fold(name));
    stores
}

#[component]
fn Header(
    list: RwSignal<Option<ListId>>,
    store: RwSignal<Option<StoreId>>,
    only_store: RwSignal<bool>,
    show_settings: RwSignal<bool>,
) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let lists = Memo::new(move |_| sync.replica.with(|r| sorted_lists(r.view())));
    let stores = Memo::new(move |_| sync.replica.with(|r| sorted_stores(r.view())));

    view! {
        <header class="bar">
            <select
                class="list-select"
                aria-label=t.lists
                on:change=move |ev| {
                    list.set(util::parse_id(&event_target_value(&ev)).map(ListId));
                }
            >
                {move || {
                    lists
                        .get()
                        .into_iter()
                        .map(|(id, name)| {
                            view! {
                                <option value=id.to_string() selected=move || list.get() == Some(id)>
                                    {name}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </select>
            <select
                class="store-select"
                aria-label=t.stores
                on:change=move |ev| {
                    store.set(util::parse_id(&event_target_value(&ev)).map(StoreId));
                }
            >
                <option value="" selected=move || store.get().is_none()>
                    {t.no_store}
                </option>
                {move || {
                    stores
                        .get()
                        .into_iter()
                        .map(|(id, name)| {
                            view! {
                                <option value=id.to_string() selected=move || store.get() == Some(id)>
                                    {name}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </select>
            <Show when=move || store.get().is_some()>
                <button
                    class="icon"
                    title=t.only_store
                    aria-label=t.only_store
                    aria-pressed=move || only_store.get().to_string()
                    on:click=move |_| only_store.update(|o| *o = !*o)
                >
                    "⛉"
                </button>
            </Show>
            <button
                class="icon"
                title=t.settings
                aria-label=t.settings
                on:click=move |_| show_settings.set(true)
            >
                "⚙"
            </button>
        </header>
    }
}

#[component]
fn StatusLine() -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    view! {
        {move || match (sync.incompatible.get(), sync.status.get()) {
            (Some(newer), _) => {
                let msg = if newer { t.update_reload } else { t.server_outdated };
                Some(view! { <p class="status error">{msg}</p> })
            }
            (None, Status::Online) => None,
            (None, Status::Connecting) => Some(view! { <p class="status">{t.connecting}</p> }),
            (None, Status::Offline) => Some(view! { <p class="status offline">{t.offline}</p> }),
        }}
        {move || {
            sync.error
                .get()
                .map(|msg| {
                    view! {
                        <p class="status error" on:click=move |_| sync.error.set(None)>
                            {msg}
                        </p>
                    }
                })
        }}
    }
}

#[component]
fn FirstList(list: RwSignal<Option<ListId>>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let name = RwSignal::new(String::new());
    let create = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let id = ListId::new();
        sync.apply(ListOp::Create {
            id,
            name: name.get_untracked(),
        });
        list.set(Some(id));
    };
    view! {
        <form class="first-list" on:submit=create>
            <input type="text" placeholder=t.first_list required bind:value=name />
            <button type="submit" class="primary">
                {t.create}
            </button>
        </form>
    }
}

#[derive(Clone, PartialEq)]
struct Row {
    id: EntryId,
    name: String,
    sub: String,
    image: Option<ImageId>,
}

fn row(state: &State, id: EntryId) -> Option<Row> {
    let t = texts();
    let entry = state.entries.get(&id)?;
    let item = state.items.get(&entry.item)?;
    let mut sub = Vec::new();
    if let Some(q) = entry.quantity {
        sub.push(format!(
            "{} {}",
            util::amount(q.amount),
            unit_label(t, q.unit)
        ));
    }
    if !entry.note.is_empty() {
        sub.push(entry.note.clone());
    }
    Some(Row {
        id,
        name: item.name.clone(),
        sub: sub.join(" · "),
        image: item.image,
    })
}

#[component]
fn Shopping(
    list: ListId,
    store: RwSignal<Option<StoreId>>,
    only_store: RwSignal<bool>,
    editing: RwSignal<Option<EntryId>>,
) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let view_data = Memo::new(move |_| {
        sync.replica.with(|r| {
            let state = r.view();
            let v = list_view(state, list, store.get(), only_store.get());
            let open: Vec<(String, Vec<Row>)> = v
                .open
                .iter()
                .map(|(cat, entries)| {
                    let title = cat
                        .and_then(|c| state.categories.get(&c))
                        .map_or_else(|| t.uncategorized.to_owned(), |c| c.name.clone());
                    (
                        title,
                        entries.iter().filter_map(|e| row(state, *e)).collect(),
                    )
                })
                .collect();
            let done: Vec<Row> = v.done.iter().filter_map(|e| row(state, *e)).collect();
            (open, done, v.hidden)
        })
    });

    let clear_done = move |_| {
        for row in view_data.get_untracked().1 {
            sync.apply(EntryOp::Remove { id: row.id });
        }
    };

    view! {
        <AddBar list editing />
        <main class="shopping">
            {move || {
                let (open, _, hidden) = view_data.get();
                if open.is_empty() && hidden == 0 {
                    return view! { <p class="center muted">{t.empty_list}</p> }.into_any();
                }
                open.into_iter()
                    .map(|(title, rows)| {
                        view! {
                            <section class="group">
                                <h2>{title}</h2>
                                <ul>
                                    {rows
                                        .into_iter()
                                        .map(|r| {
                                            let id = r.id;
                                            view! {
                                                <EntryRow
                                                    row=r
                                                    on_tap=move || sync.apply(EntryOp::Check { id })
                                                    editing
                                                />
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            </section>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
            {move || {
                let hidden = view_data.with(|v| v.2);
                (hidden > 0)
                    .then(|| {
                        view! {
                            <p class="center">
                                <button class="link" on:click=move |_| only_store.set(false)>
                                    {format!("{hidden} {}", t.other_stores)}
                                </button>
                            </p>
                        }
                    })
            }}
            <Show when=move || !view_data.with(|(_, done, _)| done.is_empty())>
                <section class="group done">
                    <h2>
                        {t.done}
                        <button class="link" on:click=clear_done>
                            {t.clear_done}
                        </button>
                    </h2>
                    <ul>
                        {move || {
                            view_data
                                .get()
                                .1
                                .into_iter()
                                .map(|r| {
                                    let id = r.id;
                                    view! {
                                        <EntryRow
                                            row=r
                                            on_tap=move || sync.apply(EntryOp::Uncheck { id })
                                            editing
                                        />
                                    }
                                })
                                .collect_view()
                        }}
                    </ul>
                </section>
            </Show>
        </main>
    }
}

#[component]
fn EntryRow(
    row: Row,
    #[prop(into)] on_tap: Callback<()>,
    editing: RwSignal<Option<EntryId>>,
) -> impl IntoView {
    let id = row.id;
    view! {
        <li class="entry">
            <button class="tap" on:click=move |_| on_tap.run(())>
                <Thumb image=row.image name=row.name.clone() />
                <span class="text">
                    <span class="name">{row.name}</span>
                    <span class="sub">{row.sub}</span>
                </span>
            </button>
            <button class="icon edit" aria-label="…" on:click=move |_| editing.set(Some(id))>
                "⋯"
            </button>
        </li>
    }
}

/// A small item photo, or the item's initial in a placeholder of the same
/// size.
#[component]
fn Thumb(image: Option<ImageId>, name: String) -> impl IntoView {
    if let Some(id) = image {
        return view! { <img class="thumb" src=api::image_url(id) alt="" loading="lazy" /> }
            .into_any();
    }
    let initial: String = name
        .chars()
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    view! { <span class="thumb" aria-hidden="true">{initial}</span> }.into_any()
}

#[derive(Clone, PartialEq)]
struct Hit {
    id: ItemId,
    name: String,
    on_list: bool,
    image: Option<ImageId>,
}

/// The main input: fuzzy search over all items, Enter adds the best match,
/// unknown names become new items. Adding opens the editor for details.
#[component]
fn AddBar(list: ListId, editing: RwSignal<Option<EntryId>>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let query = RwSignal::new(String::new());

    let hits = Memo::new(move |_| {
        let q = query.get();
        sync.replica.with(|r| {
            let state = r.view();
            search(state, &q, 8)
                .into_iter()
                .map(|id| Hit {
                    id,
                    name: state.items[&id].name.clone(),
                    image: state.items[&id].image,
                    on_list: state
                        .entries
                        .values()
                        .any(|e| e.list == list && e.item == id && e.checked_at.is_none()),
                })
                .collect::<Vec<_>>()
        })
    });
    let exact = move || {
        let q = fold(query.get().trim());
        hits.with(|h| h.iter().any(|h| fold(&h.name) == q))
    };

    let add = move |item: ItemId| {
        let id = EntryId::new();
        sync.apply(EntryOp::Add {
            id,
            list,
            item,
            quantity: None,
            note: String::new(),
        });
        query.set(String::new());
        editing.set(Some(id));
    };
    let create = move || {
        let name = query.get_untracked().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let id = ItemId::new();
        let category = sync
            .replica
            .with_untracked(|r| hol_core::suggest::category(r.view(), &name));
        sync.apply(ItemOp::Create { id, name, category });
        add(id);
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| match ev.key().as_str() {
        "Enter" => {
            ev.prevent_default();
            match hits.get_untracked().first() {
                Some(hit) => add(hit.id),
                None => create(),
            }
        }
        "Escape" => query.set(String::new()),
        _ => {}
    };

    let scanning = RwSignal::new(false);

    view! {
        <div class="add-bar">
            <button
                class="icon scan"
                title=t.scan
                aria-label=t.scan
                on:click=move |_| scanning.set(true)
            >
                "▥"
            </button>
            <input
                type="search"
                placeholder=t.add_placeholder
                aria-label=t.add_placeholder
                autocomplete="off"
                enterkeyhint="done"
                bind:value=query
                on:keydown=on_key
            />
            <Show when=move || !query.get().trim().is_empty()>
                <ul class="suggestions">
                    {move || {
                        hits.get()
                            .into_iter()
                            .map(|h| {
                                let id = h.id;
                                view! {
                                    <li>
                                        <button on:click=move |_| add(id) class:on-list=h.on_list>
                                            <Thumb image=h.image name=h.name.clone() />
                                            <span class="grow">{h.name}</span>
                                            {h.on_list.then(|| view! { <small>{t.on_list}</small> })}
                                        </button>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                    <Show when=move || !exact()>
                        <li>
                            <button class="new" on:click=move |_| create()>
                                {t.add_new}
                                ": "
                                {move || query.get().trim().to_owned()}
                            </button>
                        </li>
                    </Show>
                </ul>
            </Show>
        </div>
        <Show when=move || scanning.get()>
            <scanner::Scanner list open=scanning />
        </Show>
    }
}
