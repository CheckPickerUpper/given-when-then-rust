use std::convert::Infallible;
use std::fmt::Debug;

use super::CompareValues;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_equal",
        name: "Equal",
        explanation: "Compares two values with Rust's PartialEq.",
        example: "expect(total).to_equal(1_000);",
    },
    arguments: "expected",
};

impl<Expected> Builtin for Equal<Expected> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: Debug, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that the received value equals the expected value according to [`PartialEq`].
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect((3, "ready")).to_equal((3, "ready"));
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_equal<Expected: Debug>(self, expected: Expected)
    where
        Received: PartialEq<Expected>,
    {
        self.assert_builtin(Equal(expected));
    }
}

struct Equal<Expected>(Expected);

impl<Received: Debug + PartialEq<Expected>, Expected: Debug> Matcher<Received> for Equal<Expected> {
    type Evidence = CompareValues<Expected, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received == self.0,
            CompareValues {
                expected: self.0,
                received,
            },
        )
    }
}
