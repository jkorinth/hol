<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0003: AGPL-3.0-or-later

Status: accepted

## Decision

All code is licensed AGPL-3.0-or-later. Every source file carries SPDX
headers; third-party assets that cannot are declared in `REUSE.toml`, with
their license texts in `LICENSES/`. Dependencies must use a compatible license, enforced by
`cargo deny check` (`deny.toml`).

## Rationale

- hol is mostly used over a network. The AGPL requires that modified versions
  offered as a service share their source; the GPL would not.
- SPDX headers and the license check keep the repository ready to be made
  public at any time.
