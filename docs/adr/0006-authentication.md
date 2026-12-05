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
  prefixed `hol_`. Only its SHA-256 is stored.
- A token expires after 90 days without use. It is revoked by logout, by
  `DELETE /api/v1/devices/{id}` or `hol user revoke`, and for all devices by
  `hol user passwd` or `hol user remove`.
- Clients send the token as `Authorization: Bearer`. Browsers get it as an
  `HttpOnly; SameSite=Strict` cookie, which also authenticates the WebSocket.
- Tokens only travel over an encrypted channel: WireGuard in the VPN setup,
  TLS otherwise. With `HOL_HTTPS=true` (default) the cookie is `Secure` and
  responses carry HSTS.
- After 5 failed logins a user name is locked for 15 minutes. Unknown names
  are verified against a dummy hash and counted the same way.
- Open WebSockets are not closed when their token is revoked; they end with
  the next reconnect.

## Planned

- Proof of possession (DPoP, RFC 9449): each device holds a non-exportable
  key (Secure Enclave on iOS, WebCrypto in browsers) and signs every request
  with a server nonce, so a copied token alone is useless. The public key
  will be stored per token.
- Passkeys as an alternative to passwords for obtaining a token.

## Rationale

- A household has a handful of users; CLI management avoids an admin UI and
  an open registration endpoint.
- Bearer tokens over TLS are the common standard. Their realistic risk is
  theft from an endpoint, which idle expiry and per-device revocation limit;
  DPoP removes it.
- Storing only hashes makes a leaked database useless for impersonation.
- `SameSite=Strict` plus JSON-only endpoints rule out CSRF without extra
  tokens.
- Per-name lockout stops online guessing; IP-based limits are unreliable
  behind a reverse proxy.
- Post-quantum: the reverse proxy should negotiate hybrid key exchange
  (X25519MLKEM768, default in Caddy 2.10+ and iOS 26). With WireGuard, a
  pre-shared key per peer adds the same protection. Recorded traffic is the
  only quantum risk today, and tokens expire long before it could be
  decrypted.
