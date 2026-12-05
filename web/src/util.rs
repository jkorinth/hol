// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

use leptos::prelude::*;
use uuid::Uuid;

/// Reads a per-browser preference. Storage may be unavailable.
pub fn load(key: &str) -> Option<String> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|s| s.get_item(key).ok().flatten())
}

pub fn store(key: &str, value: Option<&str>) {
    if let Ok(Some(s)) = window().local_storage() {
        let _ = match value {
            Some(v) => s.set_item(key, v),
            None => s.remove_item(key),
        };
    }
}

pub fn parse_id(s: &str) -> Option<Uuid> {
    Uuid::parse_str(s).ok()
}

pub fn confirm(message: &str) -> bool {
    window().confirm_with_message(message).unwrap_or(false)
}

/// A rough device label for the device list, e.g. "Firefox on Linux".
pub fn device_name() -> String {
    let ua = window().navigator().user_agent().unwrap_or_default();
    let browser = ["Firefox", "Edg", "Chrome", "Safari"]
        .into_iter()
        .find(|b| ua.contains(b))
        .map_or("Browser", |b| if b == "Edg" { "Edge" } else { b });
    let os = ["iPhone", "iPad", "Android", "Mac OS", "Windows", "Linux"]
        .into_iter()
        .find(|o| ua.contains(o))
        .map_or("unknown", |o| if o == "Mac OS" { "macOS" } else { o });
    format!("{browser} on {os}")
}

/// Formats an amount without trailing zeros, with the decimal separator of
/// the UI language: 1, 1.5 or 1,5.
pub fn amount(a: f64) -> String {
    let s = format!("{a:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if crate::i18n::texts().lang == "de" {
        s.replace('.', ",")
    } else {
        s.to_owned()
    }
}
