<div align="center">

<img src="assets/readme-mascot.png" alt="Ferris peeking over the Given When Then coins" width="216" height="144">

# given-when-then

**Write Given/When/Then tests in Rust. Open the HTML report to see which step failed and what it received.**

[![crates.io](https://img.shields.io/crates/v/given-when-then?style=flat-square&color=b9472d)](https://crates.io/crates/given-when-then)
[![GitHub stars](https://img.shields.io/badge/GitHub-Stars-24292f?style=flat-square&logo=github&logoColor=white)](https://github.com/CheckPickerUpper/given-when-then-rust/stargazers)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-b9472d?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MIT or Apache 2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-0f766e?style=flat-square)](#licence)

[Live HTML report](https://checkpickerupper.github.io/given-when-then-rust/) · [Why this exists](#why-this-exists) · [Install](#install) · [Design philosophy](#design-philosophy) · [Matcher reference](#matcher-reference) · [RPG walkthrough](docs/rpg.md)

</div>

## Why this exists

Left on their own, coding agents write tests that look thorough and catch
nothing: circular checks that copy constants out of the implementation, or
hundreds of lines of setup code you have to reverse-engineer just to learn what
was tested.

The workflow this library is built for: ask an agent for edge cases you might
have missed, pick the ones that matter, and have it write those exact cases as
`given!`, `when!`, and `then!` scenarios. You read the suite like a storybook
with low cognitive load, check that **When** calls the real production code, and
open the HTML report to inspect every pass and failure. Read
[Why use it?](docs/why-given-when-then.md) for the step-by-step review loop.

## A healing potion restores up to 20 HP

The [potion scenario](tests/rpg_scenarios.rs) runs with two starting values.
The injured hero goes from 30 to 50 HP. The hero who starts at 95 HP reaches 100.

```rust
#[scenario(
    behavior = "combat.potion_healing",
    tags = ["healing"],
    "A potion restores up to 20 HP"
)]
fn potion_healing(row: &HealingCase) {
    examples! {
        injured => HealingCase { starting_hp: 30, expected_hp: 50 },
        near_full => HealingCase { starting_hp: 95, expected_hp: 100 },
    }
    given!("A hero has <starting_hp> HP", {
        let starting_hp = row.starting_hp;
    });
    when!("The hero drinks a healing potion", {
        let healed = (starting_hp + POTION_HP).min(MAX_HP);
    });
    then!("The hero has <expected_hp> HP", |check| {
        check.expect(healed).to_equal(row.expected_hp);
    });
}
```

When the potion restores only 10 HP, the report marks **Then** and shows
**Expected 50** and **Received 40** for the injured hero. Open the
[live interactive HTML report](https://checkpickerupper.github.io/given-when-then-rust/)
to inspect the failure, search cases, and filter by status or tag.

![Potion test failure in the HTML report. The injured hero has 40 HP instead of 50.](https://raw.githubusercontent.com/CheckPickerUpper/given-when-then-rust/main/assets/rpg-healing-failure.png)

## Install

Add `given-when-then` as a dev-dependency, then install `cargo-given-when-then`
once to build the HTML and JSON reports.

```sh
cargo add --dev given-when-then
cargo install --locked cargo-given-when-then
cargo given-when-then test
```

The library and the Cargo subcommand ship as separate crates so your project's
`cargo test` builds do not compile the CLI, HTML template engine, syntax
highlighter, or JUnit parser. You can run scenarios with plain `cargo test` or
`cargo nextest run` without installing the runner.

## Try it

Clone the repository and run the RPG suite directly.

```sh
git clone https://github.com/CheckPickerUpper/given-when-then-rust.git
cd given-when-then-rust
cargo test --test rpg_scenarios
cargo given-when-then test --test rpg_scenarios
```

The [RPG walkthrough](docs/rpg.md) shows how to check that a sword hit deals
8 to 12 damage, that a chest gives two coins, a key and a potion in any order,
and that a spell fails because the hero is out of mana.

To reproduce the failure screenshot, open the [potion scenario](tests/rpg_scenarios.rs)
and replace `POTION_HP` with `10` in the regular potion's **When** step. Run
`cargo given-when-then test --test rpg_scenarios`, open the printed `report.html`
path, and expand **Injured** under **Problems**. Restore `POTION_HP` to make
the test pass again.

## Design philosophy

- **Every matcher owns one job and refuses alternate spellings at compile time.**
  `to_be_empty` checks empty text or collections (`to_have_length(0)` is refused
  inside `#[feature]`). `to_have_length` counts collection elements, while
  `to_have_char_count` counts Unicode scalar values in text. `to_be_in_range`
  accepts primitive integers only; `to_approx` handles floating-point comparisons.
- **Negation exists only where the opposite has no name.** `.not()` compiles on
  matchers whose opposite has no dedicated method (such as `to_equal`,
  `to_contain`, `to_be_empty`, and `to_panic`). Where a named opposite exists
  (`to_be_some`/`to_be_none`, `to_be_ok`/`to_be_err`, `to_be_true`/`to_be_false`)
  or an inverted bound is ambiguous (`to_be_in_range`), `.not()` is absent from
  the type, so the double spelling does not compile.
- **Invalid test states fail in the compiler before tests run.** `.failing()`
  compiles only on `check.expect(...)` inside a `Then` step, so an expected
  failure cannot appear in `Given` or `When`. Missing `behavior` IDs,
  non-snake-case tags or row keys, and step placeholders that name a field missing
  from the `examples!` struct all fail compilation.
- **Scenarios live in Rust, with one source of truth.** `#[given_when_then::feature("...")]`
  expands real Rust `mod` and `fn` items into native `#[test]` functions, so
  `rustfmt`, rust-analyzer, and local helper types work inside scenario modules
  without separate `.feature` files or regex step bindings. Typed `examples!`
  rows feed both the compiled tests and the scenario catalog, so the code and
  the HTML report read the same values.
- **Every outcome stays distinct in the report.** A `.failing()` check that
  mismatches records the case as **Not yet proven**; once the code is fixed and
  the check starts matching, the run fails as an **Unexpected pass** so you
  remove `.failing()`. Skipped scenarios, `todo` scenarios, filtered-out cases
  (**Not run**), and interrupted runs (**Incomplete**) each keep their own state.
- **Failures keep both values and the failing step.** Every matcher records the
  expected value, the received value, and the step sentence where the mismatch
  happened, so the report names the exact failing step without rerunning under a
  debugger.

## Reference

Put `#[given_when_then::feature("Feature name")]` on an inline `mod` in an
integration test or a `#[cfg(test)]` module. Pass `crate = path` when the
`given-when-then` dependency is renamed in `Cargo.toml`, such as
`#[gwt::feature("Balances", crate = gwt)]`. Each feature module generates
native Rust tests and a scenario catalog. Run the tests directly with
`cargo test` or `cargo nextest run`.

Group scenarios inside a `#[feature]` module, and mark a child `mod` with
`#[rule("Rule name")]` when several scenarios share one rule or helper types.
Mark each scenario function with `#[scenario(behavior = "...", "Sentence")]`
and a stable dotted `behavior` ID, such as `combat.potion_healing`. Normal
Rust items (`use`, `const`, `struct`, helper functions) stay in place inside
feature and rule modules.

For parameterized scenarios, take the example row by shared reference
(`fn name(row: &Case)`) and place `examples! { key => expr, ... }` as the first
statement in the function. Example values must work as constants and serialize
with Serde. The generated tests and the catalog read the same values.

| Syntax | What it does |
| --- | --- |
| `tags = ["payments", "slow"]` inside `#[scenario(...)]` | Adds lower snake case tags. Filter cases by tag and status together in the report. |
| `#[ignore = "Waiting on the store credit API"]` on `fn` | Keeps the steps and ignores the generated tests. Each case shows the reason in the report. |
| `async fn` | Runs the scenario on a current-thread Tokio runtime (requires the `tokio` feature). |
| `todo` inside `#[scenario(...)]` on an empty `fn` | Declares only the scenario sentence. The report lists it as **To do**. |

The [checkout example](tests/checkout_scenarios.rs) tests a member discount.
Its [failure report](assets/checkout-failure.png) shows the discount falling
from 1,000¢ to 900¢.

## Matcher reference

Start a check with `check.expect(received)` inside a `Then` step (required when
chaining `.failing()`), or `expect(received)` anywhere in a test. Chain `.not()`
before a matcher that allows negation, and `.failing()` after `.not()` to mark
one expected failure in a `Then` step.

| Matcher | Checks | `.not()` |
| --- | --- | --- |
| `to_equal(expected)` | Value equality via `PartialEq`. | Yes |
| `to_approx(expected, tolerance)` | Two finite `f64` values differ by at most `tolerance`. | Yes |
| `to_be_in_range(range)` | A primitive integer falls inside an inclusive, exclusive, or unbounded range (`10..=20`, `10..`, `..=20`). | No |
| `to_be_true()` | A boolean flag is `true`. Use a value-showing matcher when one fits. | No |
| `to_be_false()` | A boolean flag is `false`. Use a value-showing matcher when one fits. | No |
| `to_be_some()` | An `Option` holds `Some`. | No |
| `to_be_none()` | An `Option` is `None`. | No |
| `to_be_ok()` | A `Result` holds `Ok`. | No |
| `to_be_err()` | A `Result` holds `Err`. | No |
| `to_be_empty()` | Text or a collection has no characters or items. | Yes |
| `to_have_length(count)` | A collection has `count` elements (arrays, slices, `Vec`, maps, sets). | Yes |
| `to_have_char_count(count)` | Text has `count` Unicode scalar values (`char`s). | Yes |
| `to_contain(expected)` | Text contains a substring, or a collection contains an element. | Yes |
| `to_start_with(prefix)` | Text starts with `prefix`. | Yes |
| `to_end_with(suffix)` | Text ends with `suffix`. | Yes |
| `to_have_same_items_as(expected)` | Collection items and counts match in any order; failures list missing and extra items. | Yes |
| `to_match_json_subset(expected)` | A `serde_json::Value` contains every field in `expected`; nested objects use the same subset rule, while arrays and scalars must equal `expected`. | Yes |
| `to_panic()` | A zero-argument closure panics by unwinding. | Yes |
| `to_satisfy(description, predicate)` | A one-use predicate holds over `&Received`; failures show `description` as the expected value. | Yes |

### Compile-time spelling rules in `#[feature]`

Inside a `#[feature]` module, the macro rejects redundant forms and points to
the specific matcher:

- Use `to_be_empty()` instead of `to_have_length(0)` or `to_have_char_count(0)`.
- Use `to_be_true()` or `to_be_false()` instead of `to_equal(true)` or `to_equal(false)`.
- Use the dedicated matcher instead of passing a predicate expression (such as
  `items.contains(&x)` or `text.starts_with("a")`) into `to_be_true()`, even
  when stored in a local `let` binding. Values from an `examples!` row remain
  valid arguments to `to_have_length` and `to_equal`, and helper functions
  outside `#[feature]` can still return a `bool`.

### Custom matchers

Implement `DescribeMatcher` and `Matcher<Received>` for domain assertions you
reuse across scenarios, call them with `expect(received).to(MyMatcher)`, and
register `matcher!(MyMatcher);` inside the `#[feature]` module so its
description appears in the HTML report's matcher reference.

## Run the tests and write the report

Pass Cargo or nextest flags after `test` or `nextest`. With `test`, put `--`
before arguments for the test binaries.

```sh
cargo given-when-then nextest --test rpg_scenarios -E 'not test(/near_full/)'
cargo given-when-then test --test rpg_scenarios -- --skip near_full
```

Filter scenarios by catalog metadata before the runner arguments with `--tag`,
`--behavior`, or `--feature`:

```sh
cargo given-when-then test --tag healing --test rpg_scenarios
```

The command prints case counts and the HTML report path, and names every
selected case that has no readable saved result. If the test runner succeeds
and such a case exists, the command saves both reports and exits with code 3.
Other completed runs return the test runner's exit code. If the command cannot
produce the report, it exits with code 2.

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

Pass two saved JSON reports to `compare`. Open the generated HTML to see which
cases regressed, started passing, or changed their steps or inputs.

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

Both crates are published on crates.io at version `0.3.0`:
[given-when-then](https://crates.io/crates/given-when-then) and
[cargo-given-when-then](https://crates.io/crates/cargo-given-when-then).

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option.
