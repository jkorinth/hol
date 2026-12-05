// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! UI texts. The browser language picks German or English.

pub struct Texts {
    pub lang: &'static str,
    pub username: &'static str,
    pub password: &'static str,
    pub log_in: &'static str,
    pub log_out: &'static str,
    pub login_failed: &'static str,
    pub add_placeholder: &'static str,
    pub add_new: &'static str,
    pub on_list: &'static str,
    pub done: &'static str,
    pub clear_done: &'static str,
    pub uncategorized: &'static str,
    pub empty_list: &'static str,
    pub no_store: &'static str,
    pub first_list: &'static str,
    pub create: &'static str,
    pub settings: &'static str,
    pub close: &'static str,
    pub lists: &'static str,
    pub categories: &'static str,
    pub stores: &'static str,
    pub new_list: &'static str,
    pub new_category: &'static str,
    pub new_store: &'static str,
    pub delete: &'static str,
    pub confirm_delete: &'static str,
    pub order: &'static str,
    pub not_ordered: &'static str,
    pub up: &'static str,
    pub down: &'static str,
    pub name: &'static str,
    pub details: &'static str,
    pub category: &'static str,
    pub none: &'static str,
    pub quantity: &'static str,
    pub note: &'static str,
    pub remove_from_list: &'static str,
    pub delete_item: &'static str,
    pub offline: &'static str,
    pub connecting: &'static str,
    pub units: [(&'static str, hol_core::Unit); 6],
}

use hol_core::Unit;

pub const EN: Texts = Texts {
    lang: "en",
    username: "User name",
    password: "Password",
    log_in: "Log in",
    log_out: "Log out",
    login_failed: "Login failed",
    add_placeholder: "Add item…",
    add_new: "Add new",
    on_list: "on list",
    done: "In the cart",
    clear_done: "Clear",
    uncategorized: "Other",
    empty_list: "Nothing to buy.",
    no_store: "Any store",
    first_list: "Name your first list",
    create: "Create",
    settings: "Settings",
    close: "Close",
    lists: "Lists",
    categories: "Categories",
    stores: "Stores",
    new_list: "New list",
    new_category: "New category",
    new_store: "New store",
    delete: "Delete",
    confirm_delete: "Delete for everyone?",
    order: "Category order",
    not_ordered: "not ordered",
    up: "Move up",
    down: "Move down",
    name: "Name",
    details: "Details",
    category: "Category",
    none: "None",
    quantity: "Quantity",
    note: "Note",
    remove_from_list: "Remove from list",
    delete_item: "Delete item everywhere",
    offline: "Offline – changes are sent when reconnected",
    connecting: "Connecting…",
    units: [
        ("pcs", Unit::Piece),
        ("pack", Unit::Pack),
        ("g", Unit::Gram),
        ("kg", Unit::Kilogram),
        ("ml", Unit::Milliliter),
        ("l", Unit::Liter),
    ],
};

pub const DE: Texts = Texts {
    lang: "de",
    username: "Benutzername",
    password: "Passwort",
    log_in: "Anmelden",
    log_out: "Abmelden",
    login_failed: "Anmeldung fehlgeschlagen",
    add_placeholder: "Artikel hinzufügen…",
    add_new: "Neu anlegen",
    on_list: "auf der Liste",
    done: "Im Wagen",
    clear_done: "Leeren",
    uncategorized: "Sonstiges",
    empty_list: "Nichts zu kaufen.",
    no_store: "Beliebiger Markt",
    first_list: "Name deiner ersten Liste",
    create: "Anlegen",
    settings: "Einstellungen",
    close: "Schließen",
    lists: "Listen",
    categories: "Kategorien",
    stores: "Märkte",
    new_list: "Neue Liste",
    new_category: "Neue Kategorie",
    new_store: "Neuer Markt",
    delete: "Löschen",
    confirm_delete: "Für alle löschen?",
    order: "Reihenfolge der Kategorien",
    not_ordered: "nicht einsortiert",
    up: "Nach oben",
    down: "Nach unten",
    name: "Name",
    details: "Details",
    category: "Kategorie",
    none: "Keine",
    quantity: "Menge",
    note: "Notiz",
    remove_from_list: "Von der Liste nehmen",
    delete_item: "Artikel überall löschen",
    offline: "Offline – Änderungen werden nachgereicht",
    connecting: "Verbinde…",
    units: [
        ("Stk", Unit::Piece),
        ("Pck", Unit::Pack),
        ("g", Unit::Gram),
        ("kg", Unit::Kilogram),
        ("ml", Unit::Milliliter),
        ("l", Unit::Liter),
    ],
};

/// Texts for the browser's preferred language.
pub fn texts() -> &'static Texts {
    let lang = leptos::prelude::window()
        .navigator()
        .language()
        .unwrap_or_default();
    if lang.starts_with("de") { &DE } else { &EN }
}

/// Short label of a unit.
pub fn unit_label(t: &Texts, unit: Unit) -> &'static str {
    t.units
        .iter()
        .find(|(_, u)| *u == unit)
        .map_or("", |(label, _)| label)
}
