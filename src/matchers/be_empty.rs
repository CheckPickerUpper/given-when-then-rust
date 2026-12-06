use std::convert::Infallible;
use std::marker::PhantomData;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{
    Builtin, BuiltinMatcher, CollectionLength, Comparison, ComparisonEvidence, Matcher,
    MatcherDescription,
};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_be_empty",
        name: "Be empty",
        explanation: "Checks that a collection or text has no items or characters.",
        example: "expect(cart.items()).to_be_empty();",
    },
    arguments: "",
};

/// Measures the size a collection or text reports for `to_be_empty`.
pub trait Emptiness<Measure> {
    /// The unit shown beside the received size.
    const UNIT: &'static str;

    /// Counts the items or bytes. A size of zero means the value is empty.
    fn measure_emptiness(&self) -> usize;
}

/// Measures emptiness by the number of items in a collection.
pub struct CollectionItems;

/// Measures emptiness by the number of bytes in text.
pub struct TextBytes;

impl<Received: CollectionLength + ?Sized> Emptiness<CollectionItems> for Received {
    const UNIT: &'static str = "items";

    fn measure_emptiness(&self) -> usize {
        self.count_elements()
    }
}

impl<Received: AsRef<str> + ?Sized> Emptiness<TextBytes> for Received {
    const UNIT: &'static str = "bytes";

    fn measure_emptiness(&self) -> usize {
        self.as_ref().len()
    }
}

impl<Received, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that a collection or text is empty.
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_be_empty<Measure>(self)
    where
        Received: Emptiness<Measure>,
    {
        self.assert_builtin(BeEmpty(PhantomData::<Measure>));
    }
}

struct BeEmpty<Measure>(PhantomData<Measure>);

impl<Measure> Builtin for BeEmpty<Measure> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Measure, Received: Emptiness<Measure>> Matcher<Received> for BeEmpty<Measure> {
    type Evidence = EmptyEvidence;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        let size = received.measure_emptiness();
        Comparison::from_match(
            size == 0,
            EmptyEvidence {
                size,
                unit: Received::UNIT,
            },
        )
    }
}

struct EmptyEvidence {
    size: usize,
    unit: &'static str,
}

impl ComparisonEvidence for EmptyEvidence {
    fn expected(&self) -> String {
        "empty".to_owned()
    }

    fn received(&self) -> String {
        format!("{} {}", self.size, self.unit)
    }
}
