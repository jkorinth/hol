# hol

A self-hosted, shared shopping list. Web and iOS clients, one server, live sync.

## Status

Early development. Not usable yet.

## Layout

| Path               | Purpose                                         |
| ------------------ | ----------------------------------------------- |
| `src/`             | Server (`hol` binary)                           |
| `crates/hol-core/` | Shared domain model, operations, sorting        |
| `migrations/`      | SQLite schema                                   |
| `docs/adr/`        | Architecture decision records                   |

## Development

```sh
cp .env.example .env   # never commit .env
cargo run -- user add alice
cargo run              # serve
```

Users are managed with `hol user add|passwd|remove|list`; see `hol --help`.

Checks run on every PR: `cargo fmt --check`, `cargo clippy`, `cargo test`,
`cargo deny check`, gitleaks. Run them locally with `pre-commit run --all-files`.

## License

[AGPL-3.0-or-later](LICENSE)
