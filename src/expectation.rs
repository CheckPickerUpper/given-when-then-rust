//! Matchers that retain their expected and received values in scenario failures.

use std::fmt::Display;
use std::panic::Location;

use crate::matchers::{Builtin, Comparison, CustomMatcherId, Matcher, MatcherId};
use crate::panic_location::{SourcePosition, install_panic_location_hook, observe_typed_panic};
use crate::scenario_run::{ExpectedFailure, RecordedFailingComparison, ThenCheck, UnexpectedPass};

pub use crate::matchers::recorded_comparison::{
    AssertionCall, AssertionIntent, AssertionPolarity, ExpectationFailure, RefusedExpectation,
    UnexpectedPassAssertion,
};

/// The received value and the conditions for its next comparison.
pub struct Expectation<Received, Mode = Required, Polarity: ExpectationPolarity = Affirmed> {
    inputs: Polarity::Storage<Received, Mode>,
}

/// An expectation whose matcher must agree with the received value.
pub struct Affirmed;

/// An expectation whose matcher must disagree with the received value.
pub struct Negated;

/// An assertion that must hold.
pub struct Required;

/// An assertion expected to fail in a `Then` step.
pub struct ExpectedToFail<'step>(&'step ThenCheck<'step>);

/// An expectation marked `.failing()`.
pub type FailingExpectation<'step, Received, Polarity = Affirmed> =
    Expectation<Received, ExpectedToFail<'step>, Polarity>;

impl ThenCheck<'_> {
    /// Starts an expectation in the current Then step.
    #[must_use]
    pub fn expect<Received>(&self, received: Received) -> Expectation<Received, &ThenCheck<'_>> {
        Expectation {
            inputs: sealed::Inputs {
                received,
                mode: self,
            },
        }
    }
}

impl<'step, Received, Polarity: ExpectationPolarity>
    Expectation<Received, &'step ThenCheck<'step>, Polarity>
{
    /// Expects the next assertion to fail after applying any `.not()`.
    ///
    /// In a `Then` step, a mismatch is recorded as not yet proven. A match is reported
    /// as an unexpected pass if the step finishes. An unrelated panic takes precedence.
    /// Each case can run one expected-to-fail assertion across all of its Then steps.
    #[must_use]
    pub fn failing(self) -> FailingExpectation<'step, Received, Polarity> {
        let sealed::Inputs { received, mode } = Polarity::into_inputs(self.inputs);
        Expectation {
            inputs: Polarity::from_inputs(sealed::Inputs {
                received,
                mode: ExpectedToFail(mode),
            }),
        }
    }
}

/// Starts a comparison whose failure keeps both values for the scenario report.
///
/// ```
/// use given_when_then::expect;
///
/// expect(1_000).to_equal(1_000);
/// ```
#[must_use]
pub fn expect<Received>(received: Received) -> Expectation<Received> {
    Expectation {
        inputs: sealed::Inputs {
            received,
            mode: Required,
        },
    }
}

impl<Received, Mode> Expectation<Received, Mode> {
    /// Reverses match and mismatch before applying `.failing()`. A refused
    /// comparison fails with either polarity.
    #[must_use]
    pub const fn not(self) -> Expectation<Received, Mode, Negated> {
        Expectation { inputs: self }
    }
}

mod sealed {
    use super::{
        Affirmed, AssertionPolarity, Expectation, ExpectedToFail, Negated, Required, ThenCheck,
    };

    pub trait Sealed {
        fn failing_check(&self) -> Option<&ThenCheck<'_>>;
    }

    impl Sealed for Required {
        fn failing_check(&self) -> Option<&ThenCheck<'_>> {
            None
        }
    }

    impl Sealed for &ThenCheck<'_> {
        fn failing_check(&self) -> Option<&ThenCheck<'_>> {
            None
        }
    }

    impl Sealed for ExpectedToFail<'_> {
        fn failing_check(&self) -> Option<&ThenCheck<'_>> {
            Some(self.0)
        }
    }

    pub struct Inputs<Received, Mode> {
        pub(super) received: Received,
        pub(super) mode: Mode,
    }

    pub trait Polarity {
        const POLARITY: AssertionPolarity;
        type Storage<Received, Mode>;

        fn into_inputs<Received, Mode>(
            storage: Self::Storage<Received, Mode>,
        ) -> Inputs<Received, Mode>;

        fn from_inputs<Received, Mode>(
            inputs: Inputs<Received, Mode>,
        ) -> Self::Storage<Received, Mode>;
    }

    impl Polarity for Affirmed {
        const POLARITY: AssertionPolarity = AssertionPolarity::Affirmed;
        type Storage<Received, Mode> = Inputs<Received, Mode>;

        fn into_inputs<Received, Mode>(storage: Inputs<Received, Mode>) -> Inputs<Received, Mode> {
            storage
        }

        fn from_inputs<Received, Mode>(inputs: Inputs<Received, Mode>) -> Inputs<Received, Mode> {
            inputs
        }
    }

    impl Polarity for Negated {
        const POLARITY: AssertionPolarity = AssertionPolarity::Negated;
        // Moving the whole expectation keeps `.not()` const for non-Copy inputs.
        type Storage<Received, Mode> = Expectation<Received, Mode>;

        fn into_inputs<Received, Mode>(
            storage: Expectation<Received, Mode>,
        ) -> Inputs<Received, Mode> {
            storage.inputs
        }

        fn from_inputs<Received, Mode>(
            inputs: Inputs<Received, Mode>,
        ) -> Expectation<Received, Mode> {
            Expectation { inputs }
        }
    }
}

/// Identifies whether an expectation must hold or must fail in `Then`.
#[doc(hidden)]
pub trait AssertionMode: sealed::Sealed {}

impl<Mode: sealed::Sealed> AssertionMode for Mode {}

/// Identifies whether a comparison keeps or reverses the matcher's result.
#[doc(hidden)]
pub trait ExpectationPolarity: sealed::Polarity {}

impl<Polarity: sealed::Polarity> ExpectationPolarity for Polarity {}

impl<Received, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Applies a custom typed [`Matcher`] to the received value.
    ///
    /// # Panics
    ///
    /// Panics at the call site if the comparison is refused, if a required assertion
    /// fails, or if the case already recorded a `.failing()` comparison.
    #[track_caller]
    pub fn to<Check: Matcher<Received>>(self, matcher: Check) {
        self.assert(matcher, CustomMatcherId::new(Check::DESCRIPTION.id).into());
    }

    #[track_caller]
    pub(crate) fn assert_builtin<Check: Matcher<Received> + Builtin>(self, matcher: Check) {
        self.assert(matcher, Check::DEFINITION.id());
    }

    #[track_caller]
    fn assert<Check: Matcher<Received>>(self, matcher: Check, id: MatcherId) {
        let caller = Location::caller();
        let sealed::Inputs { received, mode } = Polarity::into_inputs(self.inputs);
        let failing_check = mode.failing_check();
        if let Some(first) = failing_check.and_then(ThenCheck::first_failing_position) {
            unwind_duplicate_failing(caller, &first);
        }
        let comparison = matcher.compare(received);
        let (agreement, evidence) = match comparison {
            Comparison::Matched(evidence) => (Agreement::Match, evidence),
            Comparison::Mismatched(evidence) => (Agreement::Mismatch, evidence),
            Comparison::Refused { evidence, reason } => unwind_assertion(
                caller,
                RefusedExpectation {
                    comparison: ExpectationFailure::from_evidence(
                        id,
                        &Polarity::POLARITY,
                        &evidence,
                    ),
                    intent: match failing_check {
                        None => AssertionIntent::Required,
                        Some(_) => AssertionIntent::ExpectedToFail,
                    },
                    reason: reason.to_string(),
                },
            ),
        };
        let agreement = match (agreement, &Polarity::POLARITY) {
            (Agreement::Match, AssertionPolarity::Affirmed)
            | (Agreement::Mismatch, AssertionPolarity::Negated) => Agreement::Match,
            (Agreement::Mismatch, AssertionPolarity::Affirmed)
            | (Agreement::Match, AssertionPolarity::Negated) => Agreement::Mismatch,
        };
        let retain = |id| ExpectationFailure::from_evidence(id, &Polarity::POLARITY, &evidence);
        match (agreement, failing_check) {
            (Agreement::Match, None) => {}
            (Agreement::Mismatch, None) => {
                unwind_assertion(caller, retain(id));
            }
            (agreement, Some(check)) => {
                let (step, location) = check.assertion_location(caller);
                let recorded = match agreement {
                    Agreement::Match => {
                        RecordedFailingComparison::Passed(Box::new(UnexpectedPass {
                            step,
                            assertion: UnexpectedPassAssertion::from_evidence(
                                id,
                                &Polarity::POLARITY,
                                &evidence,
                            ),
                            location,
                            because: None,
                        }))
                    }
                    Agreement::Mismatch => {
                        RecordedFailingComparison::Mismatched(Box::new(ExpectedFailure {
                            step,
                            failure: retain(id),
                            location,
                            because: None,
                        }))
                    }
                };
                if let Err(first) = check.record_failing(recorded) {
                    unwind_duplicate_failing(caller, &first);
                }
            }
        }
    }
}

enum Agreement {
    Match,
    Mismatch,
}

fn unwind_duplicate_failing(caller: &Location<'_>, first_position: &SourcePosition) -> ! {
    unwind_assertion(
        caller,
        format!(
            "only one `.failing()` comparison is allowed per scenario case; the first was at {first_position}"
        ),
    )
}

fn unwind_assertion(caller: &Location<'_>, message: impl Display + Send + 'static) -> ! {
    install_panic_location_hook();
    observe_typed_panic(caller, &message);
    std::panic::resume_unwind(Box::new(message))
}
