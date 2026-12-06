use std::convert::Infallible;
use std::fmt::Debug;

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription, StateEvidence};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_some",
        name: "Hold a value",
        explanation: "Checks that a Rust Option contains Some.",
        example: "expect(coupon).to_be_some();",
    },
    arguments: "",
};

impl<Value: Debug, Mode: AssertionMode> Expectation<Option<Value>, Mode> {
    /// Asserts that the `Option` has a value.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(Some(5)).to_be_some();
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_some(self) {
        self.assert_builtin(BeSome);
    }
}

pub(super) struct BeSome;

impl Builtin for BeSome {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Value: Debug> Matcher<Option<Value>> for BeSome {
    type Evidence = StateEvidence<'static, Option<Value>>;
    type Refusal = Infallible;

    fn compare(self, received: Option<Value>) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.is_some(),
            StateEvidence {
                expected: "Some",
                received,
            },
        )
    }
}
