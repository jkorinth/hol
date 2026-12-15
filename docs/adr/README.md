<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Architecture decision records

One file per decision: what was decided and why. Superseded records stay,
marked with the record that replaces them.

| ADR                                   | Decision                                 |
| ------------------------------------- | ---------------------------------------- |
| [0001](0001-rust-workspace.md)        | Rust for server, shared core and web UI  |
| [0002](0002-op-log-sync.md)           | Op log as source of truth, server-ordered |
| [0003](0003-license-agpl.md)          | AGPL-3.0-or-later                        |
| [0004](0004-repo-workflow.md)         | Conventional commits, release-please     |
| [0005](0005-rust-types-as-schema.md)  | Rust types as schema, versioned ops      |
| [0006](0006-authentication.md)        | Password login, device tokens            |
| [0007](0007-web-ui.md)                | Leptos web UI, strict CSP, client sync   |
| [0008](0008-images.md)                | Item images, re-encoded on upload        |
| [0009](0009-barcode-lookup.md)        | Server-side barcode lookup, suggestions  |
| [0010](0010-image-search.md)          | Image search with attribution            |
| [0011](0011-wikidata-openmoji.md)     | Wikidata images, bundled OpenMoji        |
| [0012](0012-ios-app.md)               | iOS app on hol-core, built in CI         |
| [0013](0013-public-hardening.md)      | Hardening for a public server            |
