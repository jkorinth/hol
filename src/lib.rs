// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hol server: an append-only op log in `SQLite`, a materialized
//! [`hol_core::State`] in memory, a small JSON API and a `WebSocket` feed.

pub mod api;
pub mod auth;
pub mod config;
pub mod db;
pub mod fetch;
pub mod image_search;
pub mod images;
pub mod limits;
pub mod log;
pub mod lookup;
pub mod openmoji;
pub mod wikimedia;

pub use api::App;
pub use config::Config;
pub use log::{Log, LoggedOp};
