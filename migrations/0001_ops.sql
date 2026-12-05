-- SPDX-FileCopyrightText: The hol authors
-- SPDX-License-Identifier: AGPL-3.0-or-later

-- Append-only operation log. The source of truth; state is rebuilt from it.
-- `v` is the op format version (hol_core::OP_VERSION) the payload was written in.
CREATE TABLE ops (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id   TEXT    NOT NULL UNIQUE,
    at      INTEGER NOT NULL,
    v       INTEGER NOT NULL,
    payload TEXT    NOT NULL
) STRICT;

-- Cached materialized state at `seq`. Safe to delete at any time.
-- `v` is the state format version (hol_core::STATE_VERSION).
CREATE TABLE snapshots (
    seq   INTEGER PRIMARY KEY,
    v     INTEGER NOT NULL,
    state TEXT    NOT NULL
) STRICT;
