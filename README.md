<div align="center">

<img src="assets/readme-mascot.png" alt="Ferris peeking over the Given When Then coins" width="216" height="144">

# given-when-then

**Write Given/When/Then tests in Rust. Open the HTML report to see which step failed and what it received.**

[![crates.io](https://img.shields.io/crates/v/given-when-then?style=flat-square&color=b9472d)](https://crates.io/crates/given-when-then)
[![GitHub stars](https://img.shields.io/badge/GitHub-Stars-24292f?style=flat-square&logo=github&logoColor=white)](https://github.com/CheckPickerUpper/given-when-then-rust/stargazers)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-b9472d?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MIT or Apache 2.0](https://img.shields.io/badge/License-MIT_OR_Apache--2.0-0f766e?style=flat-square)](#license)

[Live HTML report](https://checkpickerupper.github.io/given-when-then-rust/) · [Why this exists](#why-this-exists) · [Install](#install) · [HTML report](#html-report) · [Design philosophy](#design-philosophy) · [Guides](#guides)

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

The [RPG scenario suite](tests/rpg_scenarios.rs) declares a feature, a rule, and
a parameterized scenario with two starting values. The injured hero goes from 30
to 50 HP, and the hero starting at 95 HP caps at 100.

```rust
#[given_when_then::feature("RPG combat")]
mod rpg_combat {
    #[rule("Potions cannot heal past maximum HP")]
    mod potion_cap {
        use serde::Serialize;

        const MAX_HP: u32 = 100;
        const POTION_HP: u32 = 20;

        #[derive(Serialize)]
        struct HealingCase {
            starting_hp: u32,
            expected_hp: u32,
        }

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
    }
}
```

Each scenario expands into native Rust `#[test]` functions under its module path
(`rpg_combat::potion_cap::potion_healing::injured` and `...::near_full`), so
`cargo test` and `cargo nextest run` filter and run them directly.

## Install

Add `given-when-then` (and `serde` with `derive` for `examples!` structs) as dev-dependencies, then install `cargo-given-when-then` from crates.io (`0.3.1`):

```sh
cargo add --dev given-when-then
cargo add --dev serde --features derive
cargo install --locked cargo-given-when-then
cargo given-when-then test
```

To install unreleased `0.4.0` from `main`, which embeds the shared offline HTML report shells directly inside `cargo-given-when-then`:

```sh
cargo install --locked --git https://github.com/CheckPickerUpper/given-when-then-rust cargo-given-when-then
```

Use `cargo given-when-then nextest` if `cargo-nextest` is installed to attach
per-attempt captured stdout and stderr via JUnit XML.

The library and the Cargo runner ship as separate crates so your project's
`cargo test` builds do not compile the CLI or JUnit parser. You can run
scenarios with plain `cargo test` or `cargo nextest run` without installing the
runner. `given-when-then-macros` and `given-when-then-names` are internal
support crates used by `given-when-then`; do not add them directly to your
`Cargo.toml`.

## HTML report

When a case fails, `report.html` places the expected and received diff directly
under the failing step, shows a syntax-highlighted source frame, and copies a
single-case rerun command in one click. The page also separates expected
failures (**Not yet proven** and **Unexpected pass**), expands retry attempt
history, checks Git and test-binary provenance before and after the run, and
supports keyboard search and navigation (`/` to search, `j` and `k` to jump
between problems).

Open the [live interactive HTML report](https://checkpickerupper.github.io/given-when-then-rust/)
to inspect failures, search cases, and filter by status or tag.

![Standalone HTML report showing a failing step diff, syntax-highlighted source frame, expected failure row, and expanded retry attempt](assets/report-overview.png)

Also see the [RPG potion failure screenshot](assets/rpg-healing-failure.png),
[checkout failure screenshot](assets/checkout-failure.png), and
[passing checkout run](assets/checkout-report.png).

## Design philosophy

- **One matcher per job, checked at compile time.**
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
  mismatches marks the case as **Not yet proven**; once the code is fixed and
  the check starts matching, the run fails as an **Unexpected pass** so you
  remove `.failing()`. Ignored scenarios, `todo` scenarios, filtered-out cases
  (**Not run**), and interrupted runs (**Incomplete**) each keep their own state.
- **Failures keep both values and the failing step.** Every matcher saves the
  expected value, the received value, and the step sentence where the mismatch
  happened, so the report names the exact failing step without rerunning under a
  debugger.

## Guides

| I want to... | Guide |
| --- | --- |
| Review agent-written tests with a failing and passing run | [Why use Given When Then?](docs/why-given-when-then.md) |
| Walk through a multi-scenario Rust suite | [RPG walkthrough](docs/rpg.md) |
| Use `#[feature]`, `#[rule]`, `#[scenario]`, `examples!`, `#[ignore]`, `todo`, and `async fn` | [Writing scenarios](docs/writing-scenarios.md) |
| Check the 19 built-in matchers, custom matchers, and `.failing()` | [Matchers](docs/matchers.md) |
| Filter runs, inspect exit codes, rerun one case, compare runs, or set up CI | [Running scenarios and CI](docs/running-and-ci.md) |
| Configure report settings, statuses, provenance checks, and run files | [HTML report and settings](docs/html-report.md) |
| Build, test, and contribute changes to this repository | [Contributing](CONTRIBUTING.md) |

## Versions

Crates published on crates.io from this repository are at version `0.3.1`:
[given-when-then](https://crates.io/crates/given-when-then) and
[cargo-given-when-then](https://crates.io/crates/cargo-given-when-then).
Published `0.3.1` renders reports in Rust through a separate Rust report library
crate (including `compare` and `check-settings`). Unreleased `0.4.0` on `main`
embeds the shared offline HTML report shells directly inside
`cargo-given-when-then`. `given-when-then-macros` and `given-when-then-names`
are internal support crates.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your
option.
