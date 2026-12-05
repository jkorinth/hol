<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0004: Conventional commits, release-please

Status: accepted

## Decision

- Changes land on `main` only via squash-merged PRs. The PR title is a terse
  Conventional Commit and becomes the commit message.
- Required checks: `fmt`, `clippy`, `test`, `deny`, `gitleaks`, `pr-title`.
- release-please maintains a release PR with version bump and changelog.
  Merging it tags the release; the release workflow attaches Linux binaries
  (x86_64, aarch64) to the GitHub release.
- CI build artifacts are kept for 3 days.
- Secrets live only in environment variables and GitHub secrets.
- `RELEASE_PLEASE_TOKEN` (fine-grained PAT: contents and pull requests
  read/write on this repository) is used when set, so that CI runs on release
  PRs.

## Rationale

- Squash merges keep `main` linear and make commit linting a single check on
  the PR title.
- release-please derives versions and changelogs from commit types, with no
  manual steps.
- PRs opened with the default `GITHUB_TOKEN` do not trigger workflows, so
  required checks would never run on release PRs.
- Short artifact retention limits storage use; releases are the durable
  output.
