// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hol web UI: a Leptos single-page app compiled to WebAssembly.

// Components are mostly markup; splitting them by line count hurts more
// than it helps.
#![allow(clippy::too_many_lines)]

mod api;
mod barcode;
mod editor;
mod i18n;
mod image_search;
mod scanner;
mod settings;
mod shopping;
mod sync;
mod util;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::User;
use crate::i18n::texts;
use crate::sync::Sync;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    // None: still checking; Some(None): logged out.
    let user = RwSignal::new(None::<Option<User>>);
    spawn_local(async move { user.set(Some(api::me().await.ok())) });
    let t = texts();
    if let Some(html) = document().document_element() {
        let _ = html.set_attribute("lang", t.lang);
    }
    move || match user.get() {
        None => view! { <p class="center muted">"…"</p> }.into_any(),
        Some(None) => view! { <Login on_login=move |u| user.set(Some(Some(u))) /> }.into_any(),
        Some(Some(_)) => {
            view! { <shopping::Main on_logout=move || user.set(Some(None)) /> }.into_any()
        }
    }
}

#[component]
fn Login(#[prop(into)] on_login: Callback<User>) -> impl IntoView {
    let t = texts();
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let failed = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        busy.set(true);
        spawn_local(async move {
            let device = util::device_name();
            let res = api::login(
                &username.get_untracked(),
                &password.get_untracked(),
                &device,
            )
            .await
            .and(api::me().await);
            busy.set(false);
            match res {
                Ok(user) => {
                    password.set(String::new());
                    on_login.run(user);
                }
                Err(api::ApiError::Server(msg)) => failed.set(Some(msg)),
                Err(_) => failed.set(Some(t.login_failed.into())),
            }
        });
    };

    view! {
        <form class="login" on:submit=submit>
            <h1>"hol"</h1>
            <label>
                {t.username}
                <input type="text" autocomplete="username" required bind:value=username />
            </label>
            <label>
                {t.password}
                <input
                    type="password"
                    autocomplete="current-password"
                    required
                    bind:value=password
                />
            </label>
            <button type="submit" class="primary" disabled=busy>
                {t.log_in}
            </button>
            {move || failed.get().map(|msg| view! { <p class="error">{msg}</p> })}
        </form>
    }
}

/// The sync handle of the logged-in session.
fn use_sync() -> Sync {
    expect_context::<Sync>()
}
