# hol

A self-hosted, shared shopping list. Web and iOS clients, one server, live sync.

## Status

Early development. Server and web UI work; the iOS app is next. See the
[roadmap](docs/roadmap.md).

## Layout

| Path               | Purpose                                         |
| ------------------ | ----------------------------------------------- |
| `src/`             | Server (`hol` binary)                           |
| `crates/hol-core/` | Shared domain model, ops, client sync, search   |
| `web/`             | Web UI (Leptos, WebAssembly)                    |
| `ios/`             | iOS app (SwiftUI), see [docs/ios.md](docs/ios.md) |
| `crates/hol-ffi/`  | hol-core bindings for the iOS app (UniFFI)      |
| `migrations/`      | SQLite schema                                   |
| `docs/adr/`        | Architecture decision records                   |
| `docs/roadmap.md`  | What is done and what comes next                |

## Development

With Nix and direnv, `direnv allow` enters the development shell in `.nix`
(Rust toolchain from `rust-toolchain.toml` with the wasm32 target,
wasm-bindgen, cargo-deny).

```sh
cp .env.example .env   # never commit .env
cargo run -- user add alice
cargo run              # serve
```

Users are managed with `hol user add|passwd|remove|list`; see `hol --help`.

The web UI needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli`
in the version from `Cargo.lock`:

```sh
cargo install wasm-bindgen-cli --version <version> --locked
web/build.sh            # or --release; output in web/dist
HOL_HTTPS=false cargo run   # plain HTTP on localhost, see .env.example
```

`web/e2e/smoke.py` runs a browser test against a running server.

`hol sources check` tests barcode lookup, image search and source icons
against the real external services and prints what each one answered. The
server logs every source's answer at `info`; `RUST_LOG=info,hol=debug` also
logs each outgoing request and why a file was not offered.

Checks run on every PR: `cargo fmt --check`, `cargo clippy`, `cargo test`,
`cargo deny check`, gitleaks. Run them locally with `pre-commit run --all-files`.

## License

[AGPL-3.0-or-later](LICENSE). Bundled OpenMoji graphics are CC BY-SA 4.0,
see [assets/openmoji](assets/openmoji/README.md) and `REUSE.toml`.
