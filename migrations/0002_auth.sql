-- SPDX-FileCopyrightText: The hol authors
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE users (
    id            TEXT    PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT    NOT NULL,
    created_at    INTEGER NOT NULL
) STRICT;

-- Device tokens. Only the SHA-256 of a token is stored; `id` is a public
-- handle for listing and revoking.
CREATE TABLE tokens (
    hash         TEXT    PRIMARY KEY,
    id           TEXT    NOT NULL UNIQUE,
    user_id      TEXT    NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    device       TEXT    NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL
) STRICT;

CREATE INDEX tokens_user ON tokens (user_id);
