// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hol server: an append-only op log in `SQLite`, a materialized
//! [`hol_core::State`] in memory, a small JSON API and a `WebSocket` feed.

pub mod api;
pub mod config;
pub mod log;

pub use config::Config;
pub use log::{Log, LoggedOp};
