# Contributor rules

Applies to humans and coding agents.

- **English only** in code, comments, commits, docs and issues.
- **No secrets or personal data in git, ever.** Configuration comes from
  environment variables; `.env.example` holds placeholders only. Test data is
  made up. Use `example.org` for domains.
- **Conventional Commits**, terse: title only (`feat(server): add ws endpoint`).
  A body only when the title cannot carry it. PRs are squash-merged; the PR
  title becomes the commit.
- **Decisions go into `docs/adr/`**: one short file per decision with the
  decision and its rationale, not the discussion that led there.
- Every PR must pass `cargo fmt --check`, `cargo clippy -- -D warnings`,
  `cargo test`, `cargo deny check` and gitleaks.
- Every source file starts with SPDX headers:
  `SPDX-FileCopyrightText: The hol authors` and
  `SPDX-License-Identifier: AGPL-3.0-or-later`.
- New dependencies must have an AGPL-compatible license (`deny.toml`).
