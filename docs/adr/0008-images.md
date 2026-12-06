<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0008: Item images

Status: accepted

## Decision

- `POST /api/v1/images` takes the raw image (at most 15 MB) and returns a new
  `ImageId`; `ItemOp::SetImage` attaches it to an item. `GET
  /api/v1/images/{id}` serves it to logged-in users only.
- Uploads are never stored as sent. The format is detected from the content
  (JPEG, PNG or WebP only), decoded with dimension and memory limits,
  oriented, scaled to fit 1024×1024 and re-encoded as JPEG. Transparency is
  flattened onto white.
- Images are files named `<uuid>.jpg` in `HOL_IMAGE_DIR`, written atomically.
  They never change, so they are served with `immutable` caching.
- Unreferenced images are not deleted yet.

## Rationale

- Re-encoding removes all metadata, including the GPS position and device
  serial numbers phone cameras embed, and neutralizes crafted files
  (polyglots, decoder exploits, SVG scripts) before they reach a browser.
- Limits protect against decompression bombs.
- Content sniffing instead of the client's `Content-Type` prevents type
  confusion; together with `nosniff` the browser only ever sees JPEG.
- UUID file names cannot escape the image directory.
- 1024 px is sharp on phones and keeps the household's storage small.
- Orphans are rare and small; a cleanup job can scan the op log later.
