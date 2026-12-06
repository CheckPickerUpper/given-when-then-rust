use std::convert::Infallible;
use std::fmt::Debug;

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription, StateEvidence};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_none",
        name: "Be None",
        explanation: "Checks that a Rust Option is None.",
        example: "expect(discount).to_be_none();",
    },
    arguments: "",
};

impl<Value: Debug, Mode: AssertionMode> Expectation<Option<Value>, Mode> {
    /// Asserts that the `Option` is empty.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(Option::<u32>::None).to_be_none();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_none(self) {
        self.assert_builtin(BeNone);
    }
}

struct BeNone;

impl Builtin for BeNone {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Value: Debug> Matcher<Option<Value>> for BeNone {
    type Evidence = StateEvidence<'static, Option<Value>>;
    type Refusal = Infallible;

    fn compare(self, received: Option<Value>) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.is_none(),
            StateEvidence {
                expected: "None",
                received,
            },
        )
    }
}
