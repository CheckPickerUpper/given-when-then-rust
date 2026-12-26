# Running scenarios

`cargo given-when-then` runs a Rust test suite once with `cargo test` or `cargo nextest`, joins each test binary's scenario catalog with the saved attempts, and writes `report.html` and `report.json` directly.

## Install

Add the library (and `serde` with `derive` for `examples!` structs) to your workspace as dev-dependencies, then install `cargo-given-when-then` from crates.io (`0.3.1`):

```sh
cargo add --dev given-when-then
cargo add --dev serde --features derive
cargo install --locked cargo-given-when-then
```

To install unreleased `0.4.0` from `main`, which embeds the shared offline HTML report shells directly inside `cargo-given-when-then`:

```sh
cargo install --locked --git https://github.com/CheckPickerUpper/given-when-then-rust cargo-given-when-then
```

You can also run scenarios directly with plain `cargo test` or `cargo nextest run` without installing `cargo-given-when-then`. Because generated test names follow your Rust module and function paths, standard filtering works directly:

```sh
cargo test --test rpg_scenarios rpg_combat::potion_cap::potion_healing
cargo test --test checkout_scenarios checkout::member_discounts::member_discount_applies::standard_order
```

## Running Rust suites with reports

Run scenarios through either native Rust runner:

```sh
cargo given-when-then test --test checkout_scenarios
cargo given-when-then nextest --test checkout_scenarios
```

Both subcommands pass `--no-fail-fast` to the runner so every selected case runs even after an earlier failure.

Pass native Cargo or nextest flags after `test` or `nextest`. With `test`, put `--` before arguments meant for the compiled test binaries:

```sh
cargo given-when-then test --test checkout_scenarios -- --skip large_order
cargo given-when-then nextest --test checkout_scenarios -E 'not test(/large_order/)'
```

By default, each run creates a new directory under `<target>/given-when-then`. Pass `--report-dir <PATH>` before native runner arguments to write run directories elsewhere:

```sh
cargo given-when-then nextest --report-dir ./reports --test checkout_scenarios
```

## Scenario filters

Filter by scenario metadata using repeatable `--tag <TAG>`, `--behavior <ID>`, and `--feature <NAME>` flags. Place scenario filters before any native runner arguments:

```sh
cargo given-when-then nextest --tag payments --feature Checkout --test checkout_scenarios
cargo given-when-then test --behavior checkout.member_discount --test checkout_scenarios
```

Because `cargo given-when-then` lists tests with the same arguments as the run, cases left out by filters still appear in the HTML report as **Not run**.

## Retries with nextest

To retry flaky tests in Rust, configure retries in a [nextest profile](https://nexte.st/docs/configuration/) and pass `--profile <NAME>` to `cargo given-when-then nextest`.

During a nextest run, `cargo given-when-then` writes a `nextest-tool-config.toml` file in the run directory so nextest emits `junit.xml` there. The report reader matches that JUnit XML against each attempt so captured stdout and stderr stay attached to every attempt in the HTML report.

`cargo test` runs do not write JUnit XML and omit captured stdout and stderr from the HTML report. If your workspace's nextest profile overrides the JUnit output path, the HTML report states that no JUnit file was found at the run's path.

## Rerunning one case

Run a single case from a saved `report.json` with `rerun`:

```sh
cargo given-when-then rerun --from target/given-when-then/run-20260401T120000Z-abc123/report.json --case checkout.empty_order
cargo given-when-then rerun --from target/given-when-then/run-20260401T120000Z-abc123/report.json --case checkout.member_discount/standard_order
```

For a scenario without `examples!`, pass `--case <behavior>`. For an example row, pass `--case <behavior>/<example_key>`.

`rerun` reuses the saved runner, build flags, and exact native test selection, including tests marked with `#[ignore = "..."]`. Expanding a runnable case in the report shows a **Copy rerun command** button that copies this command.

## Comparing two runs

Compare two saved runs without running tests:

```sh
cargo given-when-then compare \
  --previous target/given-when-then/run-old/report.json \
  --current target/given-when-then/run-new/report.json
```

Pass `--report-dir <PATH>` to choose where the new comparison directory is created; otherwise it is written beside the current run. `cargo given-when-then compare` writes `report.html` and `comparison.json` (`schema_version: 1`) and prints both paths.

The comparison page groups cases into regressions, newly passing cases, declaration changes (feature, rule, scenario, steps, skip reason, or example values), other status changes, added or removed cases, and unchanged cases. Both `compare` and `rerun` read `report.json` with `schema_version: 1`.

## Validating settings before a run

Check a project's settings file without running tests:

```sh
cargo given-when-then check-settings .
```

`check-settings <PROJECT>` validates `.config/given-when-then.toml` or `given-when-then.toml` and exits with code `2` on unknown keys, invalid values, or duplicate settings files. See [HTML report](html-report.md#settings) for all four keys.

## Exit codes

| Exit code | Meaning |
| --- | --- |
| `0` | The run succeeded and every selected case wrote a readable result, or `compare` or `check-settings` succeeded. |
| `2` | The command refused to run or could not finish: invalid or duplicate settings, bad arguments, missing files, or a report write error. |
| `3` | The test runner exited `0`, yet at least one selected case had no readable saved result. Both `report.html` and `report.json` are still written, and each missing case is named on stderr. |
| Runner exit code | Non-zero exit code from the test runner (forwarded as a `u8`), or `1` when the runner was terminated by a signal. |

## GitHub Actions

Run the suite with `cargo given-when-then nextest` and upload the generated HTML report even when tests fail:

```yaml
name: Scenarios

on:
  push:
  pull_request:

jobs:
  scenarios:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: taiki-e/install-action@nextest
      - name: Install cargo-given-when-then
        run: cargo install --locked cargo-given-when-then
      - name: Run scenarios
        run: cargo given-when-then nextest
      - name: Upload scenario report
        if: always()
        uses: actions/upload-artifact@v4
        with:
          name: scenario-report
          path: target/given-when-then/run-*/report.html
```
