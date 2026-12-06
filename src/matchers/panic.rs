use std::convert::Infallible;
use std::panic::UnwindSafe;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};
use crate::panic_location::catch_matcher_panic;
use crate::scenario_run::PanicMessage;

use super::{Builtin, BuiltinMatcher, Comparison, ComparisonEvidence, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_panic",
        name: "Panic",
        explanation: "Calls the supplied function once and checks whether it panics by unwinding.",
        example: "expect(|| load_required_config()).to_panic();",
    },
    arguments: "",
};

impl<Callable, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Callable, Mode, Polarity>
{
    /// Asserts that invoking the callable unwinds with a Rust panic.
    /// The callable must be [`UnwindSafe`]. An abort still ends the process.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(|| panic!("missing input")).to_panic();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_panic<Output>(self)
    where
        Callable: FnOnce() -> Output + UnwindSafe,
    {
        self.assert_builtin(Panics);
    }
}

struct Panics;

impl Builtin for Panics {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

enum PanicEvidence {
    Returned,
    Unwound(Box<dyn Any + Send>),
}

impl ComparisonEvidence for PanicEvidence {
    fn expected(&self) -> String {
        "an unwinding panic".to_owned()
    }

    fn received(&self) -> String {
        match self {
            Self::Returned => "returned normally".to_owned(),
            Self::Unwound(payload) => match PanicMessage::from_payload(payload.as_ref()) {
                PanicMessage::Text { text } => format!("panicked: {text}"),
                PanicMessage::Expectation(failure) => format!("panicked: {failure}"),
                PanicMessage::RefusedExpectation(refusal) => format!("panicked: {refusal}"),
                PanicMessage::NotText => "panicked with a non-text value".to_owned(),
            },
        }
    }
}

impl<Callable: FnOnce() -> Output + UnwindSafe, Output> Matcher<Callable> for Panics {
    type Evidence = PanicEvidence;
    type Refusal = Infallible;

    fn compare(self, callable: Callable) -> Comparison<Self::Evidence> {
        match catch_matcher_panic(callable) {
            Ok(_) => Comparison::Mismatched(PanicEvidence::Returned),
            Err(payload) => Comparison::Matched(PanicEvidence::Unwound(payload)),
        }
    }
}
use std::any::Any;
