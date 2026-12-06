use std::convert::Infallible;
use std::fmt::Debug;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, Matcher, MatcherDescription, StateEvidence};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_satisfy",
        name: "Satisfy a predicate",
        explanation: "Checks a one-use predicate and shows its description with the received value.",
        example: "expect(total).to_satisfy(\"a positive total\", |total| *total > 0);",
    },
    arguments: "description, predicate",
};

impl<Received: Debug, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts a predicate over a borrow of the received value. The description
    /// becomes the Expected value, and the predicate runs once.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect(8).to_satisfy("an even quantity", |quantity| quantity % 2 == 0);
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails. A panic from the predicate
    /// keeps its own source.
    #[track_caller]
    pub fn to_satisfy<Predicate: FnOnce(&Received) -> bool>(
        self,
        description: &str,
        predicate: Predicate,
    ) {
        self.assert_builtin(Satisfy {
            description,
            predicate,
        });
    }
}

struct Satisfy<'text, Predicate> {
    description: &'text str,
    predicate: Predicate,
}

impl<Predicate> Builtin for Satisfy<'_, Predicate> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<'text, Received: Debug, Predicate: FnOnce(&Received) -> bool> Matcher<Received>
    for Satisfy<'text, Predicate>
{
    type Evidence = StateEvidence<'text, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            (self.predicate)(&received),
            StateEvidence {
                expected: self.description,
                received,
            },
        )
    }
}
