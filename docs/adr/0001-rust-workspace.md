<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0001: Rust for server, shared core and web UI

Status: accepted

## Decision

- One Cargo workspace. The root package is the server (`hol`), built on Axum,
  Tokio and SQLx with SQLite.
- `crates/hol-core` holds the domain model, ops, state transitions and list
  ordering. It has no I/O and no async.
- The web UI will be Leptos compiled to WebAssembly, reusing `hol-core`.
- The iOS app is native SwiftUI. It may later embed `hol-core` via UniFFI.

## Rationale

- One implementation of the domain logic for server and web removes a whole
  class of drift bugs.
- A single static binary with low memory use suits a small self-hosted server.
- SQLite needs no separate service and is sufficient for a household.
- SwiftUI is required for lock-screen widgets, VisionKit barcode scanning and
  native haptics.
- The root package is the server because release-please's Rust strategy
  expects a package manifest at the workspace root.
