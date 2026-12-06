use std::convert::Infallible;

use super::TextEvidence;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_start_with",
        name: "Start with",
        explanation: "Checks whether text begins with a prefix.",
        example: "expect(path).to_start_with(\"/maps/\");",
    },
    arguments: "prefix",
};

impl Builtin for StartWith<'_> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: AsRef<str>, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that the text has the given prefix. The comparison is case-sensitive.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect("checkout").to_start_with("check");
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_start_with(self, prefix: &str) {
        self.assert_builtin(StartWith(prefix));
    }
}

struct StartWith<'text>(&'text str);

impl<'text, Received: AsRef<str>> Matcher<Received> for StartWith<'text> {
    type Evidence = TextEvidence<'text, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.as_ref().starts_with(self.0),
            TextEvidence {
                expected: self.0,
                received,
            },
        )
    }
}
