//! Write Rust scenarios once and generate a catalog and native tests.

mod json_file;
mod panic_call_site_resolution;

pub mod expectation;

pub mod matchers;

pub mod panic_location;

pub mod scenario_catalog;

pub mod scenario_run;

mod tokio_scenario;

pub use expectation::{Expectation, FailingExpectation, expect};
#[doc(hidden)]
pub use given_when_then_macros::__expand_scenarios;
pub use json_file::{
    JsonDirectoryEntry, JsonFileFailure, json_directory_entries, publish_json_file,
};
pub use matchers::{
    CompareValues, Comparison, ComparisonEvidence, DescribeMatcher, Matcher, MatcherDescription,
    MatcherId,
};
pub use scenario_catalog::CatalogRefusal;
pub use scenario_run::ThenCheck;
#[cfg(feature = "tokio")]
#[doc(hidden)]
pub use tokio_scenario::run_tokio_scenario;

/// Defines scenarios and generates one native Rust test per case, a
/// `scenario_catalog()` function, and an ignored `given_when_then_catalog` test.
///
/// Each `behavior` ID belongs to one scenario in the declaration. The catalog
/// function and test build the catalog without executing any scenario steps;
/// `cargo given-when-then` runs the ignored test to read it. Each native test
/// saves its attempt when `cargo given-when-then` runs it.
/// Declare a custom matcher in the report with a top-level `matcher!(Type);`
/// for a concrete type that implements [`DescribeMatcher`].
///
/// Write `then!(sentence, |check| { ... });` to name the Then check. An `and!` or `but!`
/// uses the same form as the phase it follows. Bindings stay in scope across all steps.
/// Use `check.expect(value).failing()` once per case to mark a comparison expected to fail.
/// Use the matcher that compares the values in the report, such as `to_contain(item)`
/// for membership. The macro diagnoses a literal or predicate with a dedicated matcher
/// when it can see the comparison in the steps.
///
/// Enable the `tokio` feature on your `given-when-then` dependency and put `async,` before a
/// scenario's sentence to use `.await` in its steps. Put `tags` and `skip` before `async` when
/// declaring them. The scenario runs on the native test's thread with Tokio's I/O and time
/// drivers enabled. Assertions in the steps and directly awaited helpers share the step tracker.
///
/// ```rust,ignore
/// use given_when_then::scenarios;
///
/// scenarios! {
///     feature!("Accounts", {
///         scenario!(behavior = "accounts.membership", async, "A new account has a member ID", {
///             given!("A request for a new account", { let request = std::future::ready(42); });
///             when!("The account opens", { let member_id = request.await; });
///             then!("It has the assigned member ID", |check| { check.expect(member_id).to_equal(42); });
///         });
///     });
/// }
/// ```
///
/// When a Boolean expression orders integers, `scenarios!` asks for
/// `to_be_in_range`, which can report the bounds and the value.
///
/// ```compile_fail,E0277,test_harness
/// use given_when_then::scenarios;
///
/// scenarios! {
///     feature!("Healing", {
///         scenario!(behavior = "proof.open_source_a70y_integer_range_advice", "Healing restores at least 50 HP", {
///             given!("The hero has 30 HP", { let health = 30_u16; });
///             when!("The hero heals", { let restored = health + 20; });
///             then!("The hero has at least 50 HP", |check| {
///                 check.expect(restored >= 50).to_be_true();
///             });
///         });
///     });
/// }
/// ```
///
/// A Boolean expression can order values outside the integer range matcher's
/// domain.
///
/// ```test_harness
/// use given_when_then::scenarios;
///
/// scenarios! {
///     feature!("Healing", {
///         scenario!(behavior = "proof.open_source_a70y_float_ordering", "A potion recovers over half a charge", {
///             given!("An empty charge meter", { let charge = 0.0_f64; });
///             when!("The potion adds 0.6 of a charge", { let restored = charge + 0.6; });
///             then!("The charge is above half", |check| {
///                 check.expect(restored > 0.5).to_be_true();
///             });
///         });
///     });
/// }
/// ```
///
/// An example's step sentences replace `<field>` with the Rust field's [`std::fmt::Display`]
/// text. Field names start with a lowercase ASCII letter or underscore and continue with
/// lowercase letters, digits or underscores. Other angle brackets and literal braces stay text.
/// Raw identifiers use their field name, such as `<type>` for `r#type`, even when Serde renames it.
///
/// ```test_harness
/// use given_when_then::scenarios;
///
/// #[derive(serde::Serialize)]
/// struct Account {
///     #[serde(rename = "account_type")]
///     r#type: &'static str,
/// }
///
/// scenarios! {
///     feature!("Accounts", {
///         scenario!(behavior = "accounts.membership", "A member opens an account", {
///             examples!(case: Account, {
///                 member => Account { r#type: "member" },
///             });
///             given!("A member chooses {<type>} while credit < 0 and status is <not-a-field> for <type>", {
///                 let selected = case.r#type;
///             });
///             when!("The member opens an account", { let opened = selected; });
///             then!("The account uses the chosen membership", |check| { assert_eq!(opened, "member"); });
///         });
///     });
/// }
///
/// #[test]
/// fn the_row_reads_the_rust_field() {
///     let catalog = serde_json::to_value(scenario_catalog().expect("The catalog builds"))
///         .expect("The catalog is JSON");
///     assert_eq!(
///         catalog.pointer("/features/0/sections/0/scenario/body/cases/rows/0/steps/given/primary"),
///         Some(&serde_json::json!("A member chooses {member} while credit < 0 and status is <not-a-field> for member")),
///     );
/// }
/// ```
///
/// A field absent from the example type fails at the step sentence:
///
/// ```compile_fail,test_harness
/// use given_when_then::scenarios;
///
/// #[derive(serde::Serialize)]
/// struct Account {
///     #[serde(rename = "account_type")]
///     r#type: &'static str,
/// }
///
/// scenarios! {
///     feature!("Accounts", {
///         scenario!(behavior = "accounts.membership", "A member opens an account", {
///             examples!(case: Account, {
///                 member => Account { r#type: "member" },
///             });
///             given!("A member chooses {<missing_type>} while credit < 0 and status is <not-a-field> for <type>", {
///                 let selected = case.r#type;
///             });
///             when!("The member opens an account", { let opened = selected; });
///             then!("The account uses the chosen membership", |check| { assert_eq!(opened, "member"); });
///         });
///     });
/// }
///
/// #[test]
/// fn the_row_reads_the_rust_field() {
///     let catalog = serde_json::to_value(scenario_catalog().expect("The catalog builds"))
///         .expect("The catalog is JSON");
///     assert_eq!(
///         catalog.pointer("/features/0/sections/0/scenario/body/cases/rows/0/steps/given/primary"),
///         Some(&serde_json::json!("A member chooses {member} while credit < 0 and status is <not-a-field> for member")),
///     );
/// }
/// ```
#[macro_export]
macro_rules! scenarios {
    ($($definition:tt)*) => {
        $crate::__expand_scenarios! { [$crate] $($definition)* }
    };
}
