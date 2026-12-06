use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt::Debug;
use std::hash::Hash;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, ComparisonEvidence, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_have_same_items_as",
        name: "Have the same items",
        explanation: "Compares item counts regardless of order and reports missing and extra items.",
        example: "expect([2, 1, 2]).to_have_same_items_as([1, 2, 2]);",
    },
    arguments: "expected",
};

impl<Received: IntoIterator, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
where
    Received::Item: Debug + Eq + Hash,
{
    /// Asserts that both collections have the same items with the same counts.
    ///
    /// Accepts collections and iterators with the same item type. Item order
    /// has no effect on the comparison.
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails.
    #[track_caller]
    pub fn to_have_same_items_as(self, expected: impl IntoIterator<Item = Received::Item>) {
        self.assert_builtin(HaveSameItemsAs(expected));
    }
}

struct HaveSameItemsAs<Expected>(Expected);

impl<Expected> Builtin for HaveSameItemsAs<Expected> {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

impl<Received: IntoIterator, Expected: IntoIterator<Item = Received::Item>> Matcher<Received>
    for HaveSameItemsAs<Expected>
where
    Received::Item: Debug + Eq + Hash,
{
    type Evidence = ItemComparison<Received::Item>;
    type Refusal = Infallible;

    fn compare(self, received: Received) -> Comparison<Self::Evidence> {
        let expected = count_items(self.0);
        let received = count_items(received);
        Comparison::from_match(expected == received, ItemComparison { expected, received })
    }
}

fn count_items<Item: Eq + Hash>(items: impl IntoIterator<Item = Item>) -> HashMap<Item, usize> {
    let mut counts = HashMap::new();
    for item in items {
        *counts.entry(item).or_insert(0) += 1;
    }
    counts
}

struct ItemComparison<Item> {
    expected: HashMap<Item, usize>,
    received: HashMap<Item, usize>,
}

impl<Item: Debug + Eq + Hash> ComparisonEvidence for ItemComparison<Item> {
    fn expected(&self) -> String {
        format_items(&self.expected, &self.received, "Missing")
    }

    fn received(&self) -> String {
        format_items(&self.received, &self.expected, "Extra")
    }
}

fn format_items<Item: Debug + Eq + Hash>(
    counts: &HashMap<Item, usize>,
    other: &HashMap<Item, usize>,
    difference: &str,
) -> String {
    let mut items: Vec<_> = counts
        .iter()
        .map(|(item, &count)| {
            let matching = other.get(item).map_or(0, |&matching| matching);
            (format!("{item:?}"), count, count.saturating_sub(matching))
        })
        .collect();
    items.sort_unstable();
    let all = items
        .iter()
        .map(|(item, count, _)| format_count(item, *count))
        .collect::<Vec<_>>()
        .join(", ");
    let unmatched = items
        .iter()
        .filter(|(_, _, unmatched)| *unmatched != 0)
        .map(|(item, _, unmatched)| format_count(item, *unmatched))
        .collect::<Vec<_>>();
    if unmatched.is_empty() {
        return format!("[{all}]");
    }
    format!("[{all}]\n{difference}: [{}]", unmatched.join(", "))
}

fn format_count(item: &str, count: usize) -> String {
    if count == 1 {
        return item.to_owned();
    }
    format!("{count} × {item}")
}
