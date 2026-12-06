<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0010: Image search and attribution

Status: accepted

## Decision

- `GET /api/v1/image-search?q=` searches Wikipedia article lead images,
  Open Food Facts products and Wikimedia Commons files, in that order. Only
  freely licensed Wikimedia images are requested.
- Results are opaque tokens kept in server memory for 15 minutes. Previews
  (`…/{token}/thumb`) and imports (`POST …/{token}`) go through the server;
  previews are re-encoded at 256 px and not stored.
- Imported images run through the upload pipeline (ADR 0008). Their source,
  author, license and original page are stored next to the image and shown
  in the item editor (`GET /api/v1/images/{id}/source`). Product images also
  fill in barcode and details when the item has none.
- Open Food Facts searches are capped at 8 per minute; beyond that only
  Wikimedia results are returned and the UI says why.
- Outgoing requests identify hol in the User-Agent; `HOL_CONTACT` adds a
  contact address from configuration. `HOL_WIKIPEDIA_URL` and
  `HOL_COMMONS_URL` set the endpoints; empty disables Wikimedia.

## Rationale

- Unpackaged items such as vegetables are rare in product databases but well
  covered by encyclopedia images.
- Tokens mean clients never name a URL for the server to fetch, so the SSRF
  protections of ADR 0009 also hold here, and the CSP stays same-origin.
- Wikimedia files carry individual licenses that require naming author and
  license; recording them at import time keeps that information with the
  image.
- Open Food Facts allows 10 searches per minute; staying below it keeps hol a
  well-behaved client.
