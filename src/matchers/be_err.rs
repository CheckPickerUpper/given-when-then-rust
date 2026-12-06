use std::convert::Infallible;
use std::fmt::Debug;

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription, StateEvidence};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_err",
        name: "Hold an error",
        explanation: "Checks that a Rust Result contains Err.",
        example: "expect(invalid_order).to_be_err();",
    },
    arguments: "",
};

impl<Value: Debug, Error: Debug, Mode: AssertionMode> Expectation<Result<Value, Error>, Mode> {
    /// Asserts that the `Result` holds an error.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(Err::<u32, _>("out of stock")).to_be_err();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_err(self) {
        self.assert_builtin(BeErr);
    }
}

struct BeErr;

impl Builtin for BeErr {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Value: Debug, Error: Debug> Matcher<Result<Value, Error>> for BeErr {
    type Evidence = StateEvidence<'static, Result<Value, Error>>;
    type Refusal = Infallible;

    fn compare(self, received: Result<Value, Error>) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.is_err(),
            StateEvidence {
                expected: "Err",
                received,
            },
        )
    }
}
