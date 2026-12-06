# Contributing

## Toolchain

`rust-toolchain.toml` pins Rust `1.100.0` (Rust 2024 edition) with the `clippy` and `rustfmt` components. Rustup installs this toolchain automatically when you run Cargo inside the repository.

## Local install

Install `cargo-given-when-then` from your local checkout:

```sh
cargo install --locked --path scenario-runner
```

## Checks

Run formatting, lints, and the full workspace test suite before sending a change:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace
```

The workspace denies compiler warnings, `unsafe_code`, `unreachable_pub`, and pedantic Clippy lints in `Cargo.toml`.

## Sending changes

Report bugs or request features at https://github.com/CheckPickerUpper/given-when-then-rust/issues.

Keep each pull request focused on one logical change, and verify that all three commands above pass locally before opening it.
