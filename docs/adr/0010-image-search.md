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
- Wikipedia is searched in the UI language, which defaults to the browser's
  and can be set in the settings. Commons, where most files are described in
  English, is searched with the English title of the best matching article
  (from its language links) and with the original term.
- Results are opaque tokens kept in server memory for 15 minutes. Previews
  (`…/{token}/thumb`) and imports (`POST …/{token}`) go through the server;
  previews are re-encoded at 256 px and not stored.
- Wikimedia images are offered only if they are suitable, checked at search
  and again at import:
  - license is public domain, CC0, CC BY or CC BY-SA (any version); GFDL-only
    and non-commercial or no-derivatives licenses are excluded;
  - no reuse restrictions except `trademarked` and `design`, which are normal
    for food packaging (so no personality rights, political or protected
    symbols, costumes, obscenity warnings, …);
  - not on the MediaWiki bad image list.
- Imported images run through the upload pipeline (ADR 0008). Source, the
  attribution the author asks for (`Attribution`, else `Artist`), license,
  license URL, original page and restrictions are stored next to the image.
  The item editor shows them with links (`GET /api/v1/images/{id}/source`);
  the settings list all credits (`GET /api/v1/image-credits`).
- Open Food Facts photos are credited as "Open Food Facts contributors",
  CC BY-SA 3.0, with a note that packaging may show trademarks. Product
  images also fill in barcode and details when the item has none.
- Open Food Facts searches are capped at 8 per minute; beyond that only
  Wikimedia results are returned and the UI says why.
- Outgoing requests identify hol in the User-Agent with the contact from
  `HOL_CONTACT`. Wikimedia search stays disabled without it.
  `HOL_WIKIPEDIA_URL` and `HOL_COMMONS_URL` set the endpoints; empty disables
  Wikimedia.
- Sources are queried independently, and `source=wikipedia|products|commons`
  restricts a request to one source. The web UI sends one request per
  source, shows results as they arrive and each source's state (searching,
  hits, busy, failed) next to its icon, so a slow or failing source does not
  hold back or hide the others. A Commons-only request repeats the Wikipedia
  query for the English title. The response reports each
  source as `ok`, `busy` or `failed`, and the UI names sources that did not
  answer instead of claiming there are no images. After a 429 or 503 a source is
  not asked again until its `Retry-After` has passed (default 1 min).
- `GET /api/v1/image-sources` lists the enabled sources;
  `…/{id}/icon` serves each site's favicon, fetched from the configured
  source once, re-encoded as a 32 px PNG and kept in memory. Without an
  icon the UI shows the source's initial.
- `MediaWiki` errors (reported with status 200) and missing API endpoints
  are failures, not empty results.
- The Open Food Facts full-text search gets 20 s instead of the usual 8 s;
  it is often slow.
- `hol sources check` tries every source once and prints errors with HTTP
  status and the source's explanation, for diagnosing a deployment.

## Rationale

- Unpackaged items such as vegetables are rare in product databases but well
  covered by encyclopedia images.
- Tokens mean clients never name a URL for the server to fetch, so the SSRF
  protections of ADR 0009 also hold here, and the CSP stays same-origin.
- Wikimedia files carry individual licenses that require naming author and
  license, ideally with links; recording them at import time keeps that
  information with the image even if the file page changes.
- GFDL requires the full license text with every copy, which an item
  thumbnail cannot reasonably provide; the other accepted licenses are
  satisfied by a linked credit.
- Images of people or of restricted symbols do not belong on a shopping list
  and carry legal risks beyond copyright.
- Resizing and re-encoding are technical changes, not adaptations, so
  ShareAlike does not apply to hol itself.
- Open Food Facts allows 10 searches per minute; staying below it keeps hol a
  well-behaved client.
- Fetching icons on demand keeps third-party logos out of the repository;
  they identify the source of a result, which is how the sites ask to be
  credited anyway.
- Wikimedia throttles or blocks API clients without a working contact in the
  User-Agent; a repository URL that is private does not count.
