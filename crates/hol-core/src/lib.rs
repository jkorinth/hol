// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared domain model for hol.
//!
//! All state changes are expressed as [`Op`]s. Applying the same sequence of
//! ops to an empty [`State`] always yields the same state, on the server and on
//! every client.

mod id;
mod model;
mod op;
pub mod replica;
pub mod schema;
pub mod search;
mod state;
pub mod suggest;
pub mod validate;
mod view;

pub use id::{CategoryId, EntryId, ImageId, ItemId, ListId, OpId, StoreId};
pub use model::{Category, Entry, Item, List, Quantity, Store, Timestamp, Unit};
pub use op::{CategoryOp, EntryOp, Envelope, ItemOp, ListOp, LoggedOp, Op, StoreOp};
pub use replica::{LocalError, Received, Replica};
pub use schema::{
    Compat, OP_VERSION, PROTOCOL_HEADER, PROTOCOL_MINOR, STATE_VERSION, SchemaError, compat,
    protocol,
};
pub use state::{ApplyError, State};
pub use validate::ValidationError;
pub use view::{ListView, list_view};
