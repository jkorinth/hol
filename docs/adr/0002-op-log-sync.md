<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0002: Op log as source of truth, server-ordered

Status: accepted

## Decision

- Every change is a small, field-level `Op`, grouped by entity (e.g.
  `EntryOp::Check`, `ItemOp::SetName`). Clients never send whole objects.
- The server appends accepted ops to an append-only `ops` table and assigns a
  monotonic `seq` and a server timestamp. The in-memory `State` is rebuilt on
  startup from the latest snapshot plus the ops after it (see 0005).
- Ops are applied in `seq` order. Concurrent edits of the same field resolve to
  the op the server received last; edits of different fields never conflict.
- Clients generate IDs (UUIDv7) and an `op_id` per op. Resubmitting an
  `op_id` is a no-op that returns the original `seq`, so retries and offline
  queues are safe.
- An op that fails validation is rejected and not logged.
- Clients load `GET /api/v1/state`, then follow `GET /api/v1/ws`. After a
  disconnect they catch up with `GET /api/v1/ops?since=<seq>`.
- Adding an item that is already on a list reopens the existing entry instead
  of creating a duplicate. The entry ID sent with that op becomes an alias of
  the existing entry, so the client's follow-up ops still apply.
- State-independent limits (lengths, quantities, barcodes) are checked only
  when an op is submitted, never on replay.

## Rationale

- A single writer with a total order gives every client the same result
  without CRDT complexity; a household rarely edits the same field at once.
- Field-level ops keep the remaining conflicts small and predictable.
- The log is small (thousands of ops per year); snapshots keep startup fast
  as it grows.
- Server timestamps avoid relying on device clocks for the "done" order.
