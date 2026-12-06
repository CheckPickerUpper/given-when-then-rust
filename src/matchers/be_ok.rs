use std::convert::Infallible;
use std::fmt::Debug;

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription, StateEvidence};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_ok",
        name: "Hold a successful result",
        explanation: "Checks that a Rust Result contains Ok.",
        example: "expect(receipt).to_be_ok();",
    },
    arguments: "",
};

impl<Value: Debug, Error: Debug, Mode: AssertionMode> Expectation<Result<Value, Error>, Mode> {
    /// Asserts that the `Result` is successful.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(Ok::<_, &str>("confirmed")).to_be_ok();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_ok(self) {
        self.assert_builtin(BeOk);
    }
}

pub(super) struct BeOk;

impl Builtin for BeOk {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Value: Debug, Error: Debug> Matcher<Result<Value, Error>> for BeOk {
    type Evidence = StateEvidence<'static, Result<Value, Error>>;
    type Refusal = Infallible;

    fn compare(self, received: Result<Value, Error>) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.is_ok(),
            StateEvidence {
                expected: "Ok",
                received,
            },
        )
    }
}
