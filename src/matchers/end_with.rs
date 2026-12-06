use std::convert::Infallible;

use super::TextEvidence;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_end_with",
        name: "End with",
        explanation: "Checks whether text ends with a suffix.",
        example: "expect(filename).to_end_with(\".rs\");",
    },
    arguments: "suffix",
};

impl Builtin for EndWith<'_> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: AsRef<str>, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that the text has the given suffix. The comparison is case-sensitive.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect("cart.rs").to_end_with(".rs");
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_end_with(self, suffix: &str) {
        self.assert_builtin(EndWith(suffix));
    }
}

struct EndWith<'text>(&'text str);

impl<'text, Received: AsRef<str>> Matcher<Received> for EndWith<'text> {
    type Evidence = TextEvidence<'text, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.as_ref().ends_with(self.0),
            TextEvidence {
                expected: self.0,
                received,
            },
        )
    }
}
