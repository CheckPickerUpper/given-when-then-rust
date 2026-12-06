<div align="center">

<img src="assets/readme-mascot.png" alt="Ferris peeking over the Given When Then coins" width="216" height="144">

# given-when-then

**Write Given/When/Then tests in Rust. Open the HTML report to see which step failed and what it received.**

[![GitHub stars](https://img.shields.io/badge/GitHub-Stars-24292f?style=flat-square&logo=github&logoColor=white)](https://github.com/CheckPickerUpper/given-when-then-rust/stargazers)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-b9472d?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MIT or Apache 2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-0f766e?style=flat-square)](#licence)

[Try it](#try-it) · [Why use it?](https://github.com/CheckPickerUpper/given-when-then-rust/blob/main/docs/why-given-when-then.md) · [Install the report command](#install) · [RPG walkthrough](docs/rpg.md) · [Reference](#reference)

</div>

## A healing potion restores up to 20 HP

The [potion scenario](tests/rpg_scenarios.rs) runs with two starting values.
The injured hero goes from 30 to 50 HP. The hero who starts at 95 HP reaches 100.

```rust
given!("A hero has <starting_hp> HP", {
    let starting_hp = row.starting_hp;
});
when!("The hero drinks a healing potion", {
    let healed = (starting_hp + POTION_HP).min(MAX_HP);
});
then!("The hero has <expected_hp> HP", |check| {
    check.expect(healed).to_equal(row.expected_hp);
});
```

When the potion restores only 10 HP, the report marks **Then** and shows
**Expected 50** and **Received 40** for the injured hero.

![Potion test failure in the HTML report. The injured hero has 40 HP instead of 50.](https://raw.githubusercontent.com/CheckPickerUpper/given-when-then-rust/main/assets/rpg-healing-failure.png)

## Try it

Clone the repository and run the RPG tests with Cargo.

```sh
git clone https://github.com/CheckPickerUpper/given-when-then-rust.git
cd given-when-then-rust
cargo test --test rpg_scenarios
```

The [RPG walkthrough](docs/rpg.md) shows how to check that a sword hit deals
8 to 12 damage, that a chest gives exactly two coins, a key and a potion, and
that a spell fails because the hero is out of mana.

## Install

From the repository directory, install the Cargo command that writes the report.

```sh
cargo install --locked --path scenario-runner
cargo given-when-then test --test rpg_scenarios
```

To reproduce the screenshot, open the [potion scenario](tests/rpg_scenarios.rs)
and replace `POTION_HP` with `10` in the regular potion's **When** step. Run
the report command again, open the printed `report.html` path, and expand
**Injured** under **Problems**. Restore the expression to make the test pass.

## Reference

Put `scenarios!` in an integration test or a `#[cfg(test)]` module. Each
declaration generates native Rust tests and a scenario catalog. Run the tests
directly with `cargo test` or `cargo nextest run`.

Group scenarios under a Feature and use a Rule when several scenarios describe
the same behavior. Give every scenario a stable dotted `behavior` ID, such as
`combat.potion_healing`.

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

The [checkout example](tests/checkout_scenarios.rs) tests a member discount.
Its [failure report](assets/checkout-failure.png) shows the discount falling
from 1,000¢ to 900¢.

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
cargo given-when-then nextest --test rpg_scenarios -E 'not test(/near_full/)'
cargo given-when-then test --test rpg_scenarios -- --skip near_full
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
