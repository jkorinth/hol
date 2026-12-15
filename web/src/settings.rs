// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Managing lists, categories and stores, including the category order that
//! makes a store's walking order.

use hol_core::search::fold;
use hol_core::{CategoryId, CategoryOp, ListId, ListOp, Op, StoreId, StoreOp};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsValue;

use crate::i18n::texts;
use crate::{api, use_sync, util};

#[component]
pub fn Settings(open: RwSignal<bool>, #[prop(into)] on_logout: Callback<()>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();

    let lists = Memo::new(move |_| {
        sync.replica.with(|r| {
            let mut v: Vec<_> = r
                .view()
                .lists
                .values()
                .map(|l| (l.id, l.name.clone()))
                .collect();
            v.sort_by_key(|(_, n)| fold(n));
            v
        })
    });
    let categories = Memo::new(move |_| {
        sync.replica.with(|r| {
            let mut v: Vec<_> = r
                .view()
                .categories
                .values()
                .map(|c| (c.id, c.name.clone()))
                .collect();
            v.sort_by_key(|(_, n)| fold(n));
            v
        })
    });
    let stores = Memo::new(move |_| {
        sync.replica.with(|r| {
            let mut v: Vec<_> = r
                .view()
                .stores
                .values()
                .map(|s| (s.id, s.name.clone()))
                .collect();
            v.sort_by_key(|(_, n)| fold(n));
            v
        })
    });

    let logout = move |_| {
        spawn_local(async move {
            let _ = api::logout().await;
            on_logout.run(());
        });
    };

    view! {
        <div class="overlay" on:click=move |_| open.set(false)>
            <div class="dialog settings" on:click=|ev| ev.stop_propagation()>
                <h2>{t.lists}</h2>
                <NamedList
                    items=Signal::derive(move || {
                        lists.get().into_iter().map(|(id, n)| (id.0, n)).collect()
                    })
                    rename=|id, name| ListOp::Rename { id: ListId(id), name }.into()
                    delete=|id| ListOp::Delete { id: ListId(id) }.into()
                    create=|name| ListOp::Create { id: ListId::new(), name }.into()
                    placeholder=t.new_list
                />
                <h2>{t.categories}</h2>
                <NamedList
                    items=Signal::derive(move || {
                        categories.get().into_iter().map(|(id, n)| (id.0, n)).collect()
                    })
                    rename=|id, name| CategoryOp::Rename { id: CategoryId(id), name }.into()
                    delete=|id| CategoryOp::Delete { id: CategoryId(id) }.into()
                    create=|name| CategoryOp::Create { id: CategoryId::new(), name }.into()
                    placeholder=t.new_category
                />
                <h2>{t.stores}</h2>
                <NamedList
                    items=Signal::derive(move || {
                        stores.get().into_iter().map(|(id, n)| (id.0, n)).collect()
                    })
                    rename=|id, name| StoreOp::Rename { id: StoreId(id), name }.into()
                    delete=|id| StoreOp::Delete { id: StoreId(id) }.into()
                    create=|name| StoreOp::Create { id: StoreId::new(), name }.into()
                    placeholder=t.new_store
                />
                {move || {
                    stores
                        .get()
                        .into_iter()
                        .map(|(id, name)| view! { <StoreOrder id name /> })
                        .collect_view()
                }}
                <Language />
                <Account />
                <ImageCredits />
                <div class="actions">
                    <button on:click=logout>{t.log_out}</button>
                    <button class="primary" on:click=move |_| open.set(false)>
                        {t.close}
                    </button>
                </div>
            </div>
        </div>
    }
}

/// Editable names with delete buttons and an input to add one.
#[component]
fn NamedList(
    #[prop(into)] items: Signal<Vec<(uuid::Uuid, String)>>,
    rename: fn(uuid::Uuid, String) -> Op,
    delete: fn(uuid::Uuid) -> Op,
    create: fn(String) -> Op,
    placeholder: &'static str,
) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let new_name = RwSignal::new(String::new());
    let add = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let name = new_name.get_untracked().trim().to_owned();
        if !name.is_empty() {
            sync.apply(create(name));
            new_name.set(String::new());
        }
    };
    view! {
        <ul class="named">
            {move || {
                items
                    .get()
                    .into_iter()
                    .map(|(id, name)| {
                        view! {
                            <li>
                                <input
                                    type="text"
                                    prop:value=name
                                    on:change=move |ev| sync.apply(rename(id, event_target_value(&ev)))
                                />
                                <button
                                    class="icon danger"
                                    title=t.delete
                                    aria-label=t.delete
                                    on:click=move |_| {
                                        if util::confirm(t.confirm_delete) {
                                            sync.apply(delete(id));
                                        }
                                    }
                                >
                                    "✕"
                                </button>
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ul>
        <form class="add-named" on:submit=add>
            <input type="text" placeholder=placeholder bind:value=new_name />
            <button type="submit">"+"</button>
        </form>
    }
}

/// Categories of a store in walking order, moved with up/down buttons.
/// Categories the store does not order yet are listed after the ordered ones.
#[component]
fn StoreOrder(id: StoreId, name: String) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let order = Memo::new(move |_| {
        sync.replica.with(|r| {
            let state = r.view();
            let Some(store) = state.stores.get(&id) else {
                return Vec::new();
            };
            let mut v: Vec<(CategoryId, String, bool)> = store
                .category_order
                .iter()
                .filter_map(|c| state.categories.get(c))
                .map(|c| (c.id, c.name.clone(), true))
                .collect();
            let mut rest: Vec<_> = state
                .categories
                .values()
                .filter(|c| !store.category_order.contains(&c.id))
                .map(|c| (c.id, c.name.clone(), false))
                .collect();
            rest.sort_by_key(|(_, n, _)| fold(n));
            v.extend(rest);
            v
        })
    });
    let swap = move |i: usize, j: usize| {
        let mut ids: Vec<CategoryId> = order.get_untracked().iter().map(|(c, _, _)| *c).collect();
        if i < ids.len() && j < ids.len() {
            ids.swap(i, j);
            sync.apply(StoreOp::SetCategoryOrder { id, order: ids });
        }
    };
    view! {
        <details class="store-order">
            <summary>{name} " – " {t.order}</summary>
            <ol>
                {move || {
                    let items = order.get();
                    let n = items.len();
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(i, (_, name, ordered))| {
                            view! {
                                <li class:unordered=!ordered>
                                    <span class="grow">{name}</span>
                                    {(!ordered).then(|| view! { <small>{t.not_ordered}</small> })}
                                    <button
                                        class="icon"
                                        title=t.up
                                        aria-label=t.up
                                        disabled=i == 0
                                        on:click=move |_| swap(i, i - 1)
                                    >
                                        "↑"
                                    </button>
                                    <button
                                        class="icon"
                                        title=t.down
                                        aria-label=t.down
                                        disabled=i + 1 == n
                                        on:click=move |_| swap(i, i + 1)
                                    >
                                        "↓"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ol>
        </details>
    }
}

/// Attribution for all imported images, loaded when opened.
#[component]
fn ImageCredits() -> impl IntoView {
    let t = texts();
    let credits = RwSignal::new(None::<Vec<api::CreditEntry>>);
    let load = move |_| {
        if credits.get_untracked().is_none() {
            spawn_local(async move {
                credits.set(Some(api::image_credits().await.unwrap_or_default()));
            });
        }
    };
    view! {
        <details class="credits" on:toggle=load>
            <summary>{t.image_credits}</summary>
            {move || {
                credits
                    .get()
                    .map(|list| {
                        if list.is_empty() {
                            return view! { <p class="muted">{t.no_credits}</p> }.into_any();
                        }
                        list.into_iter()
                            .map(|c| {
                                view! {
                                    <div class="credit-row">
                                        <img src=api::image_url(c.image) alt="" loading="lazy" />
                                        <div>
                                            <strong>{c.item}</strong>
                                            <crate::editor::Credit source=c.source />
                                        </div>
                                    </div>
                                }
                            })
                            .collect_view()
                            .into_any()
                    })
            }}
        </details>
    }
}

fn error_text(e: api::ApiError) -> String {
    match e {
        api::ApiError::Server(m) => m,
        api::ApiError::Network => texts().offline.into(),
        api::ApiError::Unauthorized | api::ApiError::NotFound => "?".into(),
    }
}

/// Signed-in devices and the password.
#[component]
fn Account() -> impl IntoView {
    let t = texts();
    let devices = RwSignal::new(None::<Vec<api::Device>>);
    let message = RwSignal::new(None::<String>);
    let current = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let repeat = RwSignal::new(String::new());
    let reload = move || {
        spawn_local(async move {
            devices.set(Some(api::devices().await.unwrap_or_default()));
        });
    };
    let load = move |_| {
        if devices.get_untracked().is_none() {
            reload();
        }
    };
    let revoke = move |id: String| {
        spawn_local(async move {
            if let Err(e) = api::revoke_device(&id).await {
                message.set(Some(error_text(e)));
            }
            reload();
        });
    };
    let change = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if new.get_untracked() != repeat.get_untracked() {
            message.set(Some(t.passwords_differ.into()));
            return;
        }
        spawn_local(async move {
            match api::change_password(&current.get_untracked(), &new.get_untracked()).await {
                Ok(()) => {
                    current.set(String::new());
                    new.set(String::new());
                    repeat.set(String::new());
                    message.set(Some(t.password_changed.into()));
                    reload();
                }
                Err(e) => message.set(Some(error_text(e))),
            }
        });
    };
    view! {
        <details class="account" on:toggle=load>
            <summary>{t.account}</summary>
            <h3>{t.devices}</h3>
            <ul class="devices">
                {move || {
                    devices
                        .get()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|d| {
                            let id = d.id.clone();
                            // Milliseconds since 1970 fit an f64 exactly.
                            #[allow(clippy::cast_precision_loss)]
                            let ms = d.last_used_at as f64;
                            let used = js_sys::Date::new(&ms.into())
                                .to_locale_date_string(t.lang, &JsValue::UNDEFINED);
                            view! {
                                <li>
                                    <span>
                                        {d.name}
                                        <small>
                                            {if d.current {
                                                format!(" ({})", t.this_device)
                                            } else {
                                                format!(" · {} {}", t.last_used, String::from(used))
                                            }}
                                        </small>
                                    </span>
                                    {(!d.current)
                                        .then(|| {
                                            view! {
                                                <button on:click=move |_| revoke(id.clone())>
                                                    {t.sign_out_device}
                                                </button>
                                            }
                                        })}
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <h3>{t.change_password}</h3>
            <form class="password" on:submit=change>
                <input
                    type="password"
                    autocomplete="current-password"
                    placeholder=t.current_password
                    aria-label=t.current_password
                    required
                    prop:value=current
                    on:input=move |ev| current.set(event_target_value(&ev))
                />
                <input
                    type="password"
                    autocomplete="new-password"
                    placeholder=t.new_password
                    aria-label=t.new_password
                    required
                    minlength="10"
                    prop:value=new
                    on:input=move |ev| new.set(event_target_value(&ev))
                />
                <input
                    type="password"
                    autocomplete="new-password"
                    placeholder=t.repeat_password
                    aria-label=t.repeat_password
                    required
                    prop:value=repeat
                    on:input=move |ev| repeat.set(event_target_value(&ev))
                />
                <button type="submit">{t.change_password}</button>
            </form>
            {move || message.get().map(|m| view! { <p class="muted">{m}</p> })}
        </details>
    }
}

/// UI language, which also picks the Wikipedia to search. Changing it
/// reloads the page.
#[component]
fn Language() -> impl IntoView {
    let t = texts();
    let current = util::load(crate::i18n::LANG_KEY).unwrap_or_default();
    let options = [("", t.language_auto), ("de", "Deutsch"), ("en", "English")];
    view! {
        <label>
            {t.language}
            <select on:change=move |ev| {
                let v = event_target_value(&ev);
                util::store(crate::i18n::LANG_KEY, (!v.is_empty()).then_some(v.as_str()));
                let _ = window().location().reload();
            }>
                {options
                    .into_iter()
                    .map(|(value, label)| {
                        view! {
                            <option value=value selected=current == value>
                                {label}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
        </label>
    }
}
