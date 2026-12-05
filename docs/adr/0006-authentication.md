<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0006: Password login, device tokens

Status: accepted

## Decision

- Users are created with `hol user add`; there is no self-registration. All
  users see and edit all lists.
- Passwords (10–1024 characters) are hashed with Argon2id (default params).
- `POST /api/v1/login` exchanges a password for a random 256-bit device token
  prefixed `hol_`. Only its SHA-256 is stored. Tokens do not expire; they are
  revoked by logout, `hol user passwd` or `hol user remove`.
- Clients send the token as `Authorization: Bearer`. Browsers get it as an
  `HttpOnly; SameSite=Strict` cookie (`Secure` unless
  `HOL_SECURE_COOKIES=false`), which also authenticates the WebSocket.
- After 5 failed logins a user name is locked for 15 minutes. Unknown names
  are verified against a dummy hash and counted the same way.
- Open WebSockets are not closed when their token is revoked; they end with
  the next reconnect.

## Rationale

- A household has a handful of users; CLI management avoids an admin UI and
  an open registration endpoint.
- Long-lived device tokens suit phones and widgets that must work without
  repeated logins. Storing only hashes makes a leaked database useless for
  impersonation.
- `SameSite=Strict` plus JSON-only endpoints rule out CSRF without extra
  tokens.
- Per-name lockout stops online guessing; IP-based limits are unreliable
  behind a reverse proxy.
- Passkeys can be added later as another way to obtain a device token.
