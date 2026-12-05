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
- Explicit versions, migrations and golden logs give the same schema-evolution
  safety as protobuf field numbers, and cover semantic changes too.
