# Contributing

## Toolchain

`rust-toolchain.toml` pins Rust `1.100.0` (Rust 2024 edition) with the `clippy` and `rustfmt` components. Rustup installs this toolchain automatically when you run Cargo inside the repository.

## Local install

Install `cargo-given-when-then` from your local checkout, and make sure `gwt-report` (from `given-when-then-report`) is installed on `PATH` or pointed to by `GWT_REPORT_BIN`:

```sh
cargo install --locked --path scenario-runner
cargo install --locked given-when-then-report
```

## Verification

Run formatting, lints, and the full workspace test suite before sending a change:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace
```

The workspace denies compiler warnings, `unsafe_code`, `unreachable_pub`, and pedantic Clippy lints in `Cargo.toml`.

## Scope and sending changes

Report bugs or request features at https://github.com/CheckPickerUpper/given-when-then-rust/issues.

- Open an issue first before larger API or macro changes so we agree on direction before code is written.
- Scenarios stay native Rust items (`#[feature]`, `#[rule]`, `#[scenario]`). Pull requests adding an external `.feature` file parser are out of scope.
- If you use an AI tool to help write a pull request, read every line, verify the behavior yourself, and make sure the three commands above pass locally before opening it.
- Keep each pull request focused on one logical change.
