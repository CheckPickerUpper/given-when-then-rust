<div align="center">

<img src="assets/readme-mascot.png" alt="Ferris peeking over the Given When Then coins" width="216" height="144">

# given-when-then

**Write Given/When/Then scenarios in Rust. Run them as native tests and see the results in an HTML report.**

[![GitHub stars](https://img.shields.io/badge/GitHub-Stars-24292f?style=flat-square&logo=github&logoColor=white)](https://github.com/CheckPickerUpper/given-when-then-rust/stargazers)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-b9472d?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MIT or Apache 2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-0f766e?style=flat-square)](#licence)

[Install](#install) · [Try it](#try-it) · [RPG walkthrough](docs/rpg.md) · [HTML report](#html-report) · [Reference](#reference)

</div>

## Install

Clone the repository and install the Cargo subcommand. The checkout pins
Rust 1.100.0 through `rust-toolchain.toml`.

```sh
git clone https://github.com/CheckPickerUpper/given-when-then-rust.git
cd given-when-then-rust
cargo install --locked --path scenario-runner
```

## Try it

Run the [checkout example](tests/checkout_scenarios.rs) as native tests. Its
standard order expects a 1,000¢ discount on a 10,000¢ order.

```sh
cargo test --test checkout_scenarios
```

## HTML report

In the checkout example, change the discount from `subtotal_cents / 10`
to `subtotal_cents * 9 / 100`. Run the standard order and open the printed
`report.html` path.

```sh
cargo given-when-then test --test checkout_scenarios -- \
  scenario_checkout_dmember_udiscount_example_standard_order --exact
```

Expand **Standard order**. The report shows **Expected 1000** and **Received
900** under **Then**. **Copy rerun command** selects that one case. Restore
the original expression to make the example pass.

![Rust checkout report showing expected 1000 and received 900 under Then.](assets/checkout-failure.png)

[See the passing checkout run](assets/checkout-report.png).

## Reference

The [checkout scenario](tests/checkout_scenarios.rs) puts the calculation
and its check in three native test steps.

```rust
given!("A member adds items worth <subtotal_cents> cents to their cart", {
    let subtotal = case.subtotal_cents;
});
when!("The member checks out", {
    let discount = member_discount(subtotal);
});
then!("The receipt shows a discount of <expected_discount_cents> cents", |check| {
    check.expect(discount).to_equal(case.expected_discount_cents);
});
```

## Scenario options

Put `scenarios!` in an integration test or a `#[cfg(test)]` module. Each
declaration generates native Rust tests and a scenario catalog. Run the tests
directly with `cargo test` or `cargo nextest run`.

Group scenarios under a Feature and use a Rule when several scenarios describe
the same behavior. Give every scenario a stable dotted `behavior` ID, such as
`checkout.member_discount`.

Use `examples!` for named, typed inputs. The example values must work as
constants and serialize with Serde. The generated tests and the catalog read
the same values.

Put these options after `behavior` and before the scenario sentence. When you
combine options, put `tags` first.

| Option | What it does |
| --- | --- |
| `tags = ["payments", "slow"]` | Adds lower snake case tags. Filter cases by tag and status together in the report. |
| `skip = "Waiting on the store credit API"` | Keeps the steps and ignores their tests. Each case shows the reason in the report. |
| `todo` | Declares only the scenario sentence. The report lists it as **To do**. |

## Matcher reference

- `to_be_in_range(10..=20)` checks an ordered value against a range. Use `10..`
  for at least 10 or `..=20` for at most 20. The report shows the expected range.
- `to_have_same_items_as(expected)` compares the items and their counts in any
  order. The report names missing and extra items. Use `to_equal` when the order
  matters.
- `to_be_empty()` checks that text or a collection is empty.
- `to_be_true()` and `to_be_false()` check boolean flags. Use a specific
  matcher such as `to_contain(item)` when it can show the values compared.

Use the named opposite when a matcher has one, such as `to_be_none()` for
`to_be_some()`. In `scenarios!`, use `to_be_empty()` for a literal zero length
and `to_be_true()` or `to_be_false()` for a literal boolean. Values from an
example row remain valid arguments to `to_have_length` and `to_equal`.

The macro checks predicates and operators written in the steps, including
predicates saved in a `let` binding. A helper function outside `scenarios!` can
still return a boolean for a flag check.

## Run the tests and write the report

Pass Cargo or nextest flags after `test` or `nextest`. With `test`, put `--`
before arguments for the test binaries.

```sh
cargo given-when-then nextest --test checkout_scenarios -E 'not test(/large_order/)'
cargo given-when-then test --test checkout_scenarios -- --skip large_order
```

The command prints case counts and the HTML report path, and names every
selected case that has no readable saved result. If the test runner succeeds
and such a case exists, the command saves both reports and exits with code 3.
Other completed runs return the test runner's exit code. If the command cannot produce the report, it exits
with code 2.

Each run writes these files to a new directory under `target/given-when-then`
by default. Pass `--report-dir` before the test runner's arguments to choose a
different parent directory.

- `report.html`, the report to open in a browser.
- `report.json`, the same report as JSON.
- `attempts/`, one JSON file for each test attempt.
- `catalogs/`, the catalog of each test binary.
- `junit.xml` and `nextest-tool-config.toml` for nextest runs. The tool config
  sends nextest's JUnit report to `junit.xml`.

Nextest records standard output and standard error from failed tests in JUnit
so the HTML report can show them. `cargo test` runs omit captured test output
from the report. If the workspace's nextest profile sets a different JUnit
path, the HTML report says it found no JUnit report at the run's path.

The command lists the tests with the same arguments as the run, so a case the
filters leave out shows **Not run** and a selected case with no result shows
**Incomplete**. Put nextest options that only `cargo nextest run` accepts,
such as retries, in a [nextest profile](https://nexte.st/docs/configuration/)
and select it with `--profile`.

The command sets `GIVEN_WHEN_THEN_RECORD_DIR` for the test run.

## Compare two runs

Pass the two saved JSON reports to `compare`. Open the generated HTML to
see which cases regressed, started passing, or changed their steps or inputs.

```sh
cargo given-when-then compare --previous baseline/report.json --current latest/report.json
```

## Settings

`.config/given-when-then.toml` at the workspace root sets how the report looks
and when it opens. Every key is optional. The command stops with exit code 2,
before it lists or runs any test, when the file has an unknown key or a bad
value.

| Key | Value | Default |
| --- | --- | --- |
| `title` | The page title | `"Scenario report"` |
| `open` | Open `report.html` after the run: `"always"`, `"on-failure"` or `"never"` | `"never"` |
| `slow` | Mark a case slow when its latest attempt takes this long, such as `"2s"` or `"500ms"` | `"5s"` |

`on-failure` opens the page when a case failed or has no result.

## Versions

The library and runner are at version 0.1.0. Pin a Git commit when adding
the library to your project.

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option.
