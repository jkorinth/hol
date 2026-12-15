<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0013: Hardening for a public server

Status: accepted

## Decision

- **Client address**: the peer address, or with `HOL_TRUSTED_PROXIES` the
  last `X-Forwarded-For` entry not from a trusted proxy. The header is never
  believed from anyone else.
- **Rate limits** per client (IPv6 per /64), as token buckets in memory:
  logins and password changes 10 at once, then one per 6 s; all other API
  requests 300 at once, then 20/s. Refused requests get 429 with
  `Retry-After`.
- **Lockout** after 5 failed logins per user name *and* address, and after
  50 per name from all addresses, for 15 minutes each.
- **Password checks** run at most two at a time; a login waiting longer than
  10 s gets 503.
- **Limits**: 60 s per request, 500 ops per batch, 8 `WebSocket`s per
  device, 4 KiB per incoming `WebSocket` message, pings every 30 s.
- **Session cookie** `__Host-hol_token` over HTTPS.
- **Accounts**: users see their devices, sign out others and change their
  password (which signs out all other devices) in the web UI; sign-ins and
  failures are logged with user and address.
- **Backups**: `hol backup FILE` writes a consistent copy of the database
  (`VACUUM INTO`) while the server runs; images are plain files next to it.

## Rationale

- Per-name lockout alone lets anyone lock a user out by guessing wrong;
  per name and address keeps that to the guesser, while the per-name cap
  still bounds guessing from many addresses.
- Argon2 is slow on purpose; unbounded parallel checks would let a login
  flood take every core.
- In-memory limits suffice for one server process and need no new
  dependency; they reset on restart, which only helps the client.
- `__Host-` cookies cannot be set by other subdomains of the same domain.
