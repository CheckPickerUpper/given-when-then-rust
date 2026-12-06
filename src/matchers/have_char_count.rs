use std::convert::Infallible;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, CompareValues, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_have_char_count",
        name: "Have character count",
        explanation: "Counts Unicode scalar values. A letter and a combining mark count separately.",
        example: "expect(\"café\").to_have_char_count(4);",
    },
    arguments: "count",
};

impl<Received: AsRef<str>, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts the number of Unicode scalar values in text. Combining marks
    /// count individually. Use `.as_bytes()` and `to_have_length` for bytes.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect("café").to_have_char_count(4);
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_have_char_count(self, count: usize) {
        self.assert_builtin(HaveCharCount(count));
    }
}

struct HaveCharCount(usize);

impl Builtin for HaveCharCount {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: AsRef<str>> Matcher<Received> for HaveCharCount {
    type Evidence = CompareValues<usize, usize>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        let count = received.as_ref().chars().count();
        Comparison::from_match(
            count == self.0,
            CompareValues {
                expected: self.0,
                received: count,
            },
        )
    }
}
