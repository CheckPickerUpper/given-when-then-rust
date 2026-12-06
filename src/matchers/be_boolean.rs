use std::convert::Infallible;

use crate::expectation::{AssertionMode, Expectation};

use super::{Builtin, BuiltinMatcher, CompareValues, Comparison, Matcher, MatcherDescription};

pub(super) const TRUE: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_true",
        name: "Be true",
        explanation: "Checks a boolean flag. Use the specific matcher when one exists.",
        example: "expect(door.locked).to_be_true();",
    },
    arguments: "",
};

pub(super) const FALSE: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_false",
        name: "Be false",
        explanation: "Checks a boolean flag. Use the specific matcher when one exists.",
        example: "expect(door.locked).to_be_false();",
    },
    arguments: "",
};

impl<Mode: AssertionMode> Expectation<bool, Mode> {
    /// Asserts that a boolean flag is true.
    /// Use the specific matcher when one exists, such as `to_contain` for membership.
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_true(self) {
        self.assert_builtin(BeBoolean::<true>);
    }

    /// Asserts that a boolean flag is false.
    /// Use the specific matcher when one exists, such as `to_be_none` for an absent value.
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_false(self) {
        self.assert_builtin(BeBoolean::<false>);
    }
}

struct BeBoolean<const EXPECTED: bool>;

impl<const EXPECTED: bool> Builtin for BeBoolean<EXPECTED> {
    const DEFINITION: BuiltinMatcher = if EXPECTED { TRUE } else { FALSE };
}

impl<const EXPECTED: bool> Matcher<bool> for BeBoolean<EXPECTED> {
    type Evidence = CompareValues<bool, bool>;
    type Refusal = Infallible;

    fn compare(self, received: bool) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received == EXPECTED,
            CompareValues {
                expected: EXPECTED,
                received,
            },
        )
    }
}
