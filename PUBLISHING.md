# Publishing

`ldlt-kiln` is published from reviewed commits on `main` using package-specific tags (e.g. `ldlt-kiln-v0.1.0`).

## Pre-publish checklist

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
cargo package -p ldlt-kiln --list
cargo publish -p ldlt-kiln --dry-run --locked
```

## Policy

- Pull-request CI runs with `contents: read` permissions and no publish credentials.
- Releases are triggered manually from reviewed commits.
- Public packages must not depend on unpublished path-only crates.
