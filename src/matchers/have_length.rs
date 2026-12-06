use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::convert::Infallible;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, CompareValues, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_have_length",
        name: "Have length",
        explanation: "Counts the elements of a collection.",
        example: "expect(cart.items()).to_have_length(3);",
    },
    arguments: "count",
};

/// A collection counted by elements. Text uses `to_have_char_count`.
pub trait CollectionLength {
    fn count_elements(&self) -> usize;
}

impl<Value: CollectionLength + ?Sized> CollectionLength for &Value {
    fn count_elements(&self) -> usize {
        (**self).count_elements()
    }
}

impl<Item> CollectionLength for [Item] {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Item, const LENGTH: usize> CollectionLength for [Item; LENGTH] {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Item> CollectionLength for Vec<Item> {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Item> CollectionLength for BTreeSet<Item> {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Item, Hasher> CollectionLength for HashSet<Item, Hasher> {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Key, Value> CollectionLength for BTreeMap<Key, Value> {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Key, Value, Hasher> CollectionLength for HashMap<Key, Value, Hasher> {
    fn count_elements(&self) -> usize {
        self.len()
    }
}

impl<Received: CollectionLength, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts the element count of a slice, array, vector, set or map.
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect([2, 4, 6]).to_have_length(3);
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_have_length(self, count: usize) {
        self.assert_builtin(HaveLength(count));
    }
}

struct HaveLength(usize);

impl Builtin for HaveLength {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: CollectionLength> Matcher<Received> for HaveLength {
    type Evidence = CompareValues<usize, usize>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        let count = received.count_elements();
        Comparison::from_match(
            count == self.0,
            CompareValues {
                expected: self.0,
                received: count,
            },
        )
    }
}
