<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Roadmap

Order reflects priority. Decisions go into [ADRs](adr/README.md); this file
only tracks what is done and what is next.

## Done

- **Core and sync** (0.1): op log with server ordering, client replica with
  offline queue, live updates over WebSocket, golden replay tests.
- **Server**: SQLite, password login (Argon2id), revocable device tokens,
  security headers and strict CSP, user management CLI.
- **Web UI**: shared lists, items in several lists with own quantities,
  one-tap shopping, fuzzy add field, category suggestions, stores with
  category order.
- **Images and lookup** (0.2): photo upload (re-encoded), barcode scanning
  with Open Food Facts lookup, image search (Wikidata, Wikipedia, Open Food
  Facts, Wikimedia Commons, bundled OpenMoji) with license filtering and
  attribution.
- **iOS app**: SwiftUI on `hol-core` via UniFFI with the web UI's features
  (shopping, editing, settings, photos, image search, barcode scanning),
  built and uploaded to TestFlight in CI.
- **Project**: CI (fmt, clippy, tests, cargo-deny, gitleaks, e2e),
  release-please with binaries, Nix dev shell.

## Next

1. **iOS app offline start**: keep the replica on the device, so the app
   opens without the server.
2. **Lock screen widget**: current list on the iOS lock screen.
3. **Public deployment**: NixOS module with TLS reverse proxy, backups and
   rollback (rate limits, lockout and backups in hol: ADR 0013).

## Later

- **Security documentation**: `SECURITY.md` with threat model, SBOM and
  build attestations for releases.
- **Stronger sign-in**: passkeys (WebAuthn); DPoP-bound tokens.
- **Per-list sharing**: today every user sees all lists.
- **iOS account settings**: devices and password change, as in the web UI.
- **Op authorship**: record which user made each change.
- **Image cleanup**: remove images no item refers to.
- **Image search**: restrict Commons to food categories.
