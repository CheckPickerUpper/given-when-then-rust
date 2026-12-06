use std::collections::{BTreeSet, HashSet};
use std::convert::Infallible;
use std::fmt::Debug;
use std::hash::{BuildHasher, Hash};

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, CompareValues, Comparison, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_contain",
        name: "Contain",
        explanation: "Checks for a substring in text or an element in a collection.",
        example: "expect(inventory).to_contain(Item::Lantern);",
    },
    arguments: "expected",
};

/// Receives a typed substring or element in `to_contain`.
pub trait Contains<Expected> {
    fn contains_value(&self, expected: &Expected) -> bool;
}

impl<Value: Contains<Expected> + ?Sized, Expected> Contains<Expected> for &Value {
    fn contains_value(&self, expected: &Expected) -> bool {
        (**self).contains_value(expected)
    }
}

impl<Expected: AsRef<str>> Contains<Expected> for str {
    fn contains_value(&self, expected: &Expected) -> bool {
        self.contains(expected.as_ref())
    }
}

impl<Expected: AsRef<str>> Contains<Expected> for String {
    fn contains_value(&self, expected: &Expected) -> bool {
        self.as_str().contains_value(expected)
    }
}

impl<Item: PartialEq<Expected>, Expected> Contains<Expected> for [Item] {
    fn contains_value(&self, expected: &Expected) -> bool {
        self.iter().any(|item| item == expected)
    }
}

impl<Item: PartialEq<Expected>, Expected> Contains<Expected> for Vec<Item> {
    fn contains_value(&self, expected: &Expected) -> bool {
        self.as_slice().contains_value(expected)
    }
}

impl<Item: PartialEq<Expected>, Expected, const LENGTH: usize> Contains<Expected>
    for [Item; LENGTH]
{
    fn contains_value(&self, expected: &Expected) -> bool {
        self.as_slice().contains_value(expected)
    }
}

impl<Item: Ord> Contains<Item> for BTreeSet<Item> {
    fn contains_value(&self, expected: &Item) -> bool {
        self.contains(expected)
    }
}

impl<Item: Eq + Hash, Hasher: BuildHasher> Contains<Item> for HashSet<Item, Hasher> {
    fn contains_value(&self, expected: &Item) -> bool {
        self.contains(expected)
    }
}

impl<Received: Debug, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts case-sensitive substring presence in text, or element membership
    /// in a slice, array, vector or set. Elements of sequences use [`PartialEq`].
    ///
    /// ```text
    /// use given_when_then::expect;
    /// expect("store credit").to_contain("credit");
    /// expect(["card", "cash"]).to_contain("cash");
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_contain<Expected: Debug>(self, expected: Expected)
    where
        Received: Contains<Expected>,
    {
        self.assert_builtin(Contain(expected));
    }
}

pub(super) struct Contain<Expected>(Expected);

impl<Expected> Builtin for Contain<Expected> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: Debug + Contains<Expected>, Expected: Debug> Matcher<Received>
    for Contain<Expected>
{
    type Evidence = CompareValues<Expected, Received>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        Comparison::from_match(
            received.contains_value(&self.0),
            CompareValues {
                expected: self.0,
                received,
            },
        )
    }
}
