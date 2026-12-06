# Matchers

Matchers compare values and store the expected and received text for the HTML report when an assertion fails or is marked `.failing()`.

## Entry points

Inside `then!` (and any `and!` or `but!` step after `then!`), start assertions with `check.expect(received)`. Outside `Then` steps, such as in helper functions or plain Rust tests, call `given_when_then::expect(received)`.

```rust
use given_when_then::expect;

expect(42).to_equal(42);
```

## Negation

Twelve built-in matchers accept `.not()` before the matcher method to reverse match and mismatch:

```rust
check.expect(&loot).not().to_contain("cursed relic");
```

A refused comparison (for example, `NaN` in `to_approx` or a non-object in `to_match_json_subset`) still fails with either polarity.

The six boolean, `Option`, and `Result` matchers do not accept `.not()`. Call their named opposites instead: `to_be_false()` for `to_be_true()`, `to_be_none()` for `to_be_some()`, and `to_be_err()` for `to_be_ok()`. `to_be_in_range` is affirmed only.

## Built-in matchers

All 19 built-in matchers are listed below.

| Matcher | Accepted types and arguments | Polarity |
| --- | --- | --- |
| `to_equal(expected)` | `Received: Debug + PartialEq<Expected>`, `Expected: Debug` | `.not()` |
| `to_contain(expected)` | `Received: Debug + Contains<Expected>` (`str`, `String`, slice, array, `Vec`, `BTreeSet`, `HashSet`, or `&` to them), `Expected: Debug`; case-sensitive for text | `.not()` |
| `to_have_length(count)` | `Received: CollectionLength` (slice, array, `Vec`, `BTreeSet`, `HashSet`, `BTreeMap`, `HashMap`, or `&` to them), `count: usize` | `.not()` |
| `to_have_same_items_as(expected)` | `Received: IntoIterator` with `Item: Debug + Eq + Hash`, `expected: impl IntoIterator<Item = Received::Item>`; compares elements and counts in any order | `.not()` |
| `to_have_char_count(count)` | `Received: AsRef<str>`, `count: usize`; counts Unicode scalar values (`chars().count()`) | `.not()` |
| `to_be_empty()` | `Received: Emptiness<Measure>` (any `CollectionLength` collection or `AsRef<str>` text) | `.not()` |
| `to_start_with(prefix)` | `Received: AsRef<str>`, `prefix: &str`; case-sensitive | `.not()` |
| `to_end_with(suffix)` | `Received: AsRef<str>`, `suffix: &str`; case-sensitive | `.not()` |
| `to_approx(expected, tolerance)` | `Received: Into<f64>`, `expected: f64`, `tolerance: f64`; operands must be finite and tolerance must be finite and non-negative, else refused | `.not()` |
| `to_panic()` | `Callable: FnOnce() -> Output + UnwindSafe` | `.not()` |
| `to_satisfy(description, predicate)` | `Received: Debug`, `description: &str`, `predicate: FnOnce(&Received) -> bool` | `.not()` |
| `to_match_json_subset(expected)` | `Received: Debug + Serialize`, `expected: serde_json::Value`; `expected` must be a JSON object, else refused; nested objects match as subsets and arrays or scalars compare as whole values | `.not()` |
| `to_be_true()` | `bool` | Opposite: `to_be_false()` |
| `to_be_false()` | `bool` | Opposite: `to_be_true()` |
| `to_be_some()` | `Option<T>` (`T: Debug`) | Opposite: `to_be_none()` |
| `to_be_none()` | `Option<T>` (`T: Debug`) | Opposite: `to_be_some()` |
| `to_be_ok()` | `Result<T, E>` (`T: Debug, E: Debug`) | Opposite: `to_be_err()` |
| `to_be_err()` | `Result<T, E>` (`T: Debug, E: Debug`) | Opposite: `to_be_ok()` |
| `to_be_in_range(range)` | Primitive integers (`i8`, `i16`, `i32`, `i64`, `i128`, `isize`, `u8`, `u16`, `u32`, `u64`, `u128`, `usize`), `range: impl RangeBounds<Received>` (such as `10..=20`, `10..`, `..=20`) | Affirmed only |

## Compile-time matcher spelling checks

Inside `#[feature]`, the macro inspects assertions written in steps (including predicates stored in a local `let` binding) and diagnoses weaker spellings when a dedicated matcher can record both compared values in the report:

- `to_have_length(0)` and `to_have_char_count(0)` with a literal zero require `to_be_empty()`.
- `to_equal(true)` and `to_equal(false)` with a literal boolean require `to_be_true()` or `to_be_false()`.
- `expect(a == b).to_be_true()` and `expect(a != b).to_be_true()` diagnose in favor of `to_equal` or `.not().to_equal`.
- `expect(!flag).to_be_true()` diagnoses in favor of `to_be_false()`.
- `expect(opt.is_some()).to_be_true()`, `is_none()`, `is_ok()`, `is_err()`, `is_empty()`, `contains(x)`, `starts_with(p)`, and `ends_with(s)` diagnose in favor of `to_be_some`, `to_be_none`, `to_be_ok`, `to_be_err`, `to_be_empty`, `to_contain`, `to_start_with`, and `to_end_with`.
- Integer ordering comparisons (`<`, `<=`, `>`, `>=`) inside `to_be_true()` or `to_be_false()` diagnose in favor of `to_be_in_range`. Ordering comparisons on non-integer types such as `f64` stay allowed in `to_be_true()`.
- Compound boolean expressions using `&&` or `||` diagnose in favor of separate checks (or `to_satisfy` with a description when checking a combined condition or a `.failing()` expectation).

Values read from an `examples!` row stay valid arguments to `to_equal` and `to_have_length`, even when one row holds `0` or `false`. Helper functions defined outside `#[feature]` can still return `bool` for `to_be_true()` or `to_be_false()`.

## Expected failures

Use `.failing()` on a `check.expect(...)` call inside a `Then` step to track a known bug without failing the suite:

```rust
then!("The hero has 100 HP", |check| {
    check.expect(healed).failing().to_equal(100);
});
```

Rules for `.failing()`:

- `.failing()` is only available on `ThenCheck::expect`, not on standalone `given_when_then::expect`.
- At most one `.failing()` assertion can run per scenario case across all `Then`, `And`, and `But` steps. Running a second `.failing()` assertion panics and fails the case.
- When the comparison mismatches, the test passes and the report records the case as **Not yet proven**.
- When the comparison matches, the test fails and the report records the case as **Unexpected pass** so you know to remove `.failing()`.
- If an unrelated assertion fails or the test panics elsewhere in the case, the status stays **Failed**.
- `.not()` applies before `.failing()`. Negation reverses match and mismatch first, and `.failing()` then expects the negated check to fail:

```rust
check.expect(&items).not().failing().to_contain("expired");
```

## Custom matchers

Define a custom matcher by implementing `DescribeMatcher` and `Matcher<Received>` (both re-exported from `given_when_then` and defined in [`src/matchers/mod.rs`](../src/matchers/mod.rs)):

- `DescribeMatcher` provides `const DESCRIPTION: MatcherDescription` with `id`, `name`, `explanation`, and `example`.
- `Matcher<Received>` sets `type Evidence: ComparisonEvidence`, `type Refusal: std::error::Error` (use `std::convert::Infallible` when the matcher does not refuse), and `compare(self, received: Received) -> Comparison<Self::Evidence, Self::Refusal>`.
- `compare` returns `Comparison::Matched(evidence)`, `Comparison::Mismatched(evidence)`, `Comparison::Refused { evidence, reason }`, or `Comparison::from_match(matched, evidence)`.
- `CompareValues { expected, received }` implements `ComparisonEvidence` for any `Debug` types by formatting both values with `{:#?}`.

```rust
#[given_when_then::feature("On-call schedule")]
mod on_call {
    use std::convert::Infallible;
    use given_when_then::{
        CompareValues, Comparison, DescribeMatcher, Matcher, MatcherDescription,
    };

    #[derive(Debug)]
    struct Shift {
        start: u8,
        end: u8,
    }

    struct HaveAdjacentShifts;

    impl DescribeMatcher for HaveAdjacentShifts {
        const DESCRIPTION: MatcherDescription = MatcherDescription {
            id: "on_call.have_adjacent_shifts",
            name: "Have adjacent shifts",
            explanation: "Checks that each shift starts when the previous one ends.",
            example: "check.expect(shifts.as_slice()).to(HaveAdjacentShifts);",
        };
    }

    impl<'schedule> Matcher<&'schedule [Shift]> for HaveAdjacentShifts {
        type Evidence = CompareValues<&'static str, &'schedule [Shift]>;
        type Refusal = Infallible;

        fn compare(self, shifts: &'schedule [Shift]) -> Comparison<Self::Evidence, Self::Refusal> {
            let adjacent = shifts
                .iter()
                .zip(shifts.iter().skip(1))
                .all(|(before, after)| before.end == after.start);
            Comparison::from_match(
                adjacent,
                CompareValues {
                    expected: "each shift starts when the previous one ends",
                    received: shifts,
                },
            )
        }
    }

    matcher!(HaveAdjacentShifts);

    #[scenario(behavior = "on_call.no_gaps", "Consecutive shifts have no gap")]
    fn no_gaps() {
        given!("Two shifts covering 09:00 to 16:00", {
            let shifts = [Shift { start: 9, end: 12 }, Shift { start: 12, end: 16 }];
        });
        when!("The schedule is checked", {});
        then!("Each shift starts when the previous shift ends", |check| {
            check.expect(shifts.as_slice()).to(HaveAdjacentShifts);
        });
    }
}
```

Call a custom matcher with `.to(MyMatcher)`. Custom matchers work with `.not()` and `.failing()`. Registering `matcher!(MyMatcher);` directly inside the `#[feature]` module adds its `MatcherDescription` to the HTML report's **Matchers** section.
