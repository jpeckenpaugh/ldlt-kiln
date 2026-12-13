# Lodolite Kiln (`ldlt-kiln`)

Lodolite Kiln is a reproducible build, packaging, simulation, and verification toolchain for Lodolite Brix appliances.

## Workspace layout

- `crates/ldlt-kiln` — `kiln` CLI and library modules for recipe parsing, build, run, replay, and verify.
- `recipes/` — Versioned build recipes (`checkers-demo.toml`).
- `fixtures/` — Shared deterministic behavioral fixtures (`checkers-opening.json`).
- `docs/` — Provenance and engineering documentation.

## Quick start

```sh
cargo run -p ldlt-kiln -- build --target wasm32-unknown-unknown
cargo run -p ldlt-kiln -- run --host terminal
cargo run -p ldlt-kiln -- replay fixtures/checkers-opening.json
cargo run -p ldlt-kiln -- verify --targets native,wasm
```

## Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```
