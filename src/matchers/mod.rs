mod approx;
mod be_boolean;
mod be_empty;
mod be_err;
mod be_in_range;
mod be_none;
mod be_ok;
mod be_some;
mod contain;
mod end_with;
mod equal;
mod have_char_count;
mod have_length;
mod have_same_items_as;
mod identity;
mod json_subset;
mod panic;
#[doc(hidden)]
pub mod predicate_spelling;
pub(crate) mod recorded_comparison;
mod satisfy;
mod start_with;

use std::convert::Infallible;
use std::fmt::Debug;

use serde::{Deserialize, Serialize};

pub use be_empty::{CollectionItems, Emptiness, TextBytes};
pub use be_in_range::RangeInteger;
pub use contain::Contains;
pub use have_length::CollectionLength;
pub use identity::{CustomMatcherId, MatcherId, MatcherKind};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MatcherDescription<Text = &'static str, Identity = Text> {
    pub id: Identity,
    pub name: Text,
    pub explanation: Text,
    pub example: Text,
}

impl MatcherDescription<String, CustomMatcherId> {
    #[must_use]
    pub fn into_catalog(self) -> MatcherDescription<String, MatcherId> {
        self.map_id(MatcherId::from)
    }
}

impl<Text, Identity> MatcherDescription<Text, Identity> {
    pub(crate) fn map_id<Mapped>(
        self,
        map: impl FnOnce(Identity) -> Mapped,
    ) -> MatcherDescription<Text, Mapped> {
        MatcherDescription {
            id: map(self.id),
            name: self.name,
            explanation: self.explanation,
            example: self.example,
        }
    }
}

impl<Identity> MatcherDescription<&str, Identity> {
    pub(crate) fn own_text(self) -> MatcherDescription<String, Identity> {
        MatcherDescription {
            id: self.id,
            name: self.name.to_owned(),
            explanation: self.explanation.to_owned(),
            example: self.example.to_owned(),
        }
    }
}

pub trait DescribeMatcher {
    const DESCRIPTION: MatcherDescription;
}

pub trait Matcher<Received>: DescribeMatcher {
    type Evidence: ComparisonEvidence;
    type Refusal: std::error::Error;

    fn compare(self, received: Received) -> Comparison<Self::Evidence, Self::Refusal>;
}

pub enum Comparison<Evidence, Refusal = Infallible> {
    Matched(Evidence),
    Mismatched(Evidence),
    Refused { evidence: Evidence, reason: Refusal },
}

impl<Evidence, Refusal> Comparison<Evidence, Refusal> {
    #[must_use]
    pub fn from_match(matched: bool, evidence: Evidence) -> Self {
        if matched {
            return Self::Matched(evidence);
        }
        Self::Mismatched(evidence)
    }
}

pub trait ComparisonEvidence {
    fn expected(&self) -> String;
    fn received(&self) -> String;
}

pub struct CompareValues<Expected, Received> {
    pub expected: Expected,
    pub received: Received,
}

impl<Expected: Debug, Received: Debug> ComparisonEvidence for CompareValues<Expected, Received> {
    fn expected(&self) -> String {
        format!("{:#?}", self.expected)
    }

    fn received(&self) -> String {
        format!("{:#?}", self.received)
    }
}

pub(crate) trait Builtin {
    const DEFINITION: BuiltinMatcher;
}

impl<Check: Builtin> DescribeMatcher for Check {
    const DESCRIPTION: MatcherDescription = Check::DEFINITION.description;
}

pub(crate) struct BuiltinMatcher {
    description: MatcherDescription,
    arguments: &'static str,
}

impl BuiltinMatcher {
    pub(crate) const fn id(&self) -> MatcherId {
        MatcherId::builtin(self)
    }
}

const BUILT_INS: &[BuiltinMatcher] = &[
    equal::DEFINITION,
    contain::DEFINITION,
    have_length::DEFINITION,
    have_same_items_as::DEFINITION,
    have_char_count::DEFINITION,
    be_empty::DEFINITION,
    be_boolean::TRUE,
    be_boolean::FALSE,
    start_with::DEFINITION,
    end_with::DEFINITION,
    approx::DEFINITION,
    panic::DEFINITION,
    be_some::DEFINITION,
    be_none::DEFINITION,
    be_ok::DEFINITION,
    be_err::DEFINITION,
    be_in_range::DEFINITION,
    satisfy::DEFINITION,
    json_subset::DEFINITION,
];

pub fn builtin_matchers() -> impl Iterator<Item = MatcherDescription<String, MatcherId>> {
    BUILT_INS
        .iter()
        .map(|matcher| matcher.description.map_id(|_| matcher.id()).own_text())
}

struct TextEvidence<'text, Received> {
    expected: &'text str,
    received: Received,
}

impl<Received: AsRef<str>> ComparisonEvidence for TextEvidence<'_, Received> {
    fn expected(&self) -> String {
        format!("{:?}", self.expected)
    }

    fn received(&self) -> String {
        format!("{:?}", self.received.as_ref())
    }
}

struct StateEvidence<'text, Received> {
    expected: &'text str,
    received: Received,
}

impl<Received: Debug> ComparisonEvidence for StateEvidence<'_, Received> {
    fn expected(&self) -> String {
        self.expected.to_owned()
    }

    fn received(&self) -> String {
        format!("{:#?}", self.received)
    }
}

#[cfg(test)]
pub(crate) fn equality_matcher_id() -> MatcherId {
    equal::DEFINITION.id()
}
