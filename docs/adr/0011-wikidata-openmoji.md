<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0011: Wikidata images and bundled OpenMoji graphics

Status: accepted

## Decision

- Image search asks Wikidata first: items matching the term in the UI
  language (`wbsearchentities`), then each item's image (P18; preferred rank
  first, never deprecated), looked up on Commons with the same suitability
  checks and attribution as other Commons files (ADR 0010). The item's
  description is shown under its name. `HOL_WIKIDATA_URL` sets the endpoint;
  empty disables it.
- About 180 OpenMoji graphics for groceries, drugstore and household items
  are bundled as SVG (`assets/openmoji`) and embedded into the binary. They
  are found by German and English keywords (OpenMoji tags, Unicode CLDR
  annotations, a few added by hand) with the same fuzzy matching as item
  search, rendered with resvg and stored like any imported image.
- OpenMoji results are always available and listed last; the UI shows them
  at once while external sources are still searching.
- Each imported graphic is credited with its author, "OpenMoji", CC BY-SA 4.0
  and a link to its OpenMoji page. Files that cannot carry SPDX headers are
  covered by `REUSE.toml`; license texts are in `LICENSES/` and ship with
  releases.
- Results naming the same file (Wikidata, Wikipedia) are shown once, under
  the better ranked source.

## Rationale

- Wikidata items name the one image that represents them, in any language;
  Commons full-text search mostly returns unrelated or poorly described files.
- Bundled graphics need no network, have one consistent style and a single,
  clear license, and cover common groceries the external sources miss.
- OpenMoji was chosen over MIT/Apache-licensed sets for its German-made extras
  (Brezel, Maultasche, Kaffeebohne) and style; ShareAlike only binds the
  graphics, which hol ships unchanged and credits individually.
- SVGs keep the repository small and render sharply at any size; resvg runs
  with external references disabled.
