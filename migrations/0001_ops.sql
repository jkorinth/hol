-- SPDX-FileCopyrightText: The hol authors
-- SPDX-License-Identifier: AGPL-3.0-or-later

-- Append-only operation log. The source of truth; state is rebuilt from it.
CREATE TABLE ops (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id   TEXT    NOT NULL UNIQUE,
    at      INTEGER NOT NULL,
    payload TEXT    NOT NULL
) STRICT;
