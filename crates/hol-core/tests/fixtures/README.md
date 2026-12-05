<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Golden op logs

`ops-v<N>.jsonl` holds every op variant in format version N, one per line,
with the server timestamp in `at`. Existing lines are frozen: never edit or
remove them. When a variant is added, append lines for it.
`tests/golden.rs` replays them to prove that old logs still load.

When `OP_VERSION` is bumped, add `ops-v<N+1>.jsonl` and keep the old files.
