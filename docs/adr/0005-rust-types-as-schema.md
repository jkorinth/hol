<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0005: Rust types as the schema

Status: accepted

## Decision

- The types in `hol-core` are the only definition of the data model and the
  wire format (JSON via serde). No protobuf or separate IDL.
- The web UI uses `hol-core` directly. The iOS app uses it via UniFFI, which
  generates Swift types and bindings for `apply` and the list view.
- Persisted and transmitted data is versioned:
  - Every op carries `v` (`OP_VERSION`); a missing `v` means 1. Older ops are
    upgraded on decode by a chain of JSON migrations in `schema.rs`.
    Migrations are append-only.
  - New fields need `#[serde(default)]`. Variants and fields are never
    renamed or removed without a version bump and migration.
  - `apply` must accept every op that was ever accepted. Stricter validation
    goes into new op variants or the API layer, not into replay.
  - Frozen golden logs (`crates/hol-core/tests/fixtures/ops-v<N>.jsonl`) are
    replayed in CI to enforce this.
- The sync protocol has a version `major.minor`, independent of the app's
  release version:
  - The major is `OP_VERSION`. Bump it, with a migration, for any change an
    older client cannot skip: changed JSON, new values of existing enums, or
    new ops that change state older clients show (e.g. merging items).
  - Bump `PROTOCOL_MINOR` for new ops and fields an older client can skip and
    still show correct state for everything it knows (e.g. a new item field
    with its own set op).
  - There is no patch level: changing what `apply` does changes the state
    clients compute, which is a major change.
  - The server sends `hol-protocol: major.minor` on every response. Clients
    stop syncing on another major and say who needs updating. Within a
    major, clients skip ops with an unknown `entity` or `type` and keep
    their sequence moving; they say once that an update would show more.
- State snapshots (`STATE_VERSION`) are a cache only, written every 500 ops.
  Snapshots of another version are ignored and rebuilt from the log.
- If a non-Rust client ever needs a formal schema, generate JSON Schema from
  the Rust types (`schemars`).

## Rationale

- Sharing code, not just types, keeps sync and ordering logic identical on
  every client; protobuf would only share data structures.
- serde types stay idiomatic; protobuf-generated types would need a mapping
  layer.
- JSON is easy to inspect, and its size is irrelevant at this scale.
- Major.minor lets app builds that lag behind the server, such as TestFlight
  builds, keep syncing through additions they cannot show. Old ops need no
  minor: every server op carries the server's major, so an unknown op at the
  client's own major can only be from a newer minor.
- Explicit versions, migrations and golden logs give the same schema-evolution
  safety as protobuf field numbers, and cover semantic changes too.
