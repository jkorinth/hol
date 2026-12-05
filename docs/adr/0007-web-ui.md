<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0007: Web UI

Status: accepted

## Decision

- The web UI is a Leptos client-side app (`web/`), compiled to WebAssembly
  with `cargo` and `wasm-bindgen` (`web/build.sh`), without trunk. The hol
  server serves it from `HOL_WEB_DIR` with an SPA fallback to `index.html`.
- Strict security headers on every response: a Content-Security-Policy that
  allows only same-origin resources, no inline script or style
  (`'wasm-unsafe-eval'` is the only exception), plus `nosniff`,
  `no-referrer`, same-origin COOP/CORP, `frame-ancestors 'none'` and a
  minimal Permissions-Policy. API responses are `no-store`.
- Static files are served precompressed (gzip, built at release time). API
  responses are not compressed, since they can contain tokens (BREACH).
- Client sync lives in `hol-core` (`Replica`), so every client shares it:
  local ops apply immediately on top of the last confirmed state; the
  server's op stream (WebSocket) moves them into the confirmed state in
  server order. Pending ops are sent one batch at a time, in order, and
  retried until confirmed. Fuzzy item search is also in `hol-core`.
- Texts are German or English, chosen by the browser language.
- An end-to-end test (`web/e2e/smoke.py`, Playwright with Chrome) runs in CI
  with two users, covering live sync and offline queuing.

## Rationale

- Leptos reuses the domain code directly; see ADR 0001.
- Building without trunk keeps the HTML free of inline scripts, which a
  strict CSP requires.
- Optimistic updates make one-tap shopping feel instant even on weak mobile
  connections; sending in order prevents an op from overtaking the op it
  depends on (e.g. adding an entry for an item still being created).
- Putting sync and search in `hol-core` means the iOS app gets the same
  behavior via UniFFI instead of a reimplementation.
