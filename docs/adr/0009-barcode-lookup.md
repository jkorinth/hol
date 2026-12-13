<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0009: Barcode lookup and suggestions

Status: accepted

## Decision

- Products are looked up by barcode in Open Food Facts, by the server:
  `GET /api/v1/lookup/{barcode}` returns name, brand, quantity and whether an
  image exists; `POST /api/v1/lookup/{barcode}/image` imports that image
  through the normal image pipeline (ADR 0008).
- Clients send only the barcode (8–14 digits). The server builds every URL
  itself; image URLs from the response are fetched only from the Open Food
  Facts image hosts over HTTPS (or the configured base origin), with
  redirects disabled, timeouts and size limits.
- `HOL_OPEN_FOOD_FACTS_URL` sets the base URL; empty disables lookups.
- Outgoing TLS uses rustls with aws-lc-rs, which negotiates post-quantum
  hybrid key exchange.
- Known barcodes add the existing item without a lookup. New items get a
  category suggested from similarly named items of the household
  (`hol_core::suggest`), which also applies to items typed in by name.
- The web UI scans with the browser's `BarcodeDetector` where available,
  otherwise decodes camera frames in WebAssembly with rxing (EAN/UPC only),
  and always offers typing the number. The camera needs a secure context
  (HTTPS or localhost); the UI says so instead of failing silently. The iOS
  app will use VisionKit.

## Rationale

- Server-side lookups keep the web UI's CSP same-origin only and keep users'
  IP addresses and shopping habits away from a third party.
- Accepting only a barcode and allowlisting hosts leaves no way to make the
  server request arbitrary URLs (SSRF).
- Learning categories from the household's own items fits its own naming
  and store layout better than a global mapping, and needs no data upload.
- `BarcodeDetector` is missing in Firefox, Safari and desktop Chrome on
  Linux; decoding locally keeps camera frames on the device. Limiting rxing
  to retail formats keeps the WebAssembly small.
- The e2e test scans a fake camera showing an EAN-13 code in headless
  Chrome, which has no `BarcodeDetector`, so it covers the wasm decoder.
