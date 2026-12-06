//! Domain filters evaluated against the catalogs collected for a native run.

use std::collections::BTreeSet;
use std::fmt::{self, Display};

use given_when_then::scenario_catalog::{
    FeatureSection, ScenarioBody, ScenarioCases, SkippedCases,
};
use given_when_then_names::{BehaviorId, BehaviorIdRefusal, Tag, TagRefusal};
use nextest_metadata::RustBinaryId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{BinaryEvidence, NativeTest};

/// Which catalog fields must match for a scenario to run.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ScenarioFilters {
    first: ScenarioCriterion,
    remaining: Vec<ScenarioCriterion>,
}

/// A requested tag, behavior ID, or Feature name.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ScenarioCriterion {
    Tag(Tag),
    Behavior(BehaviorId),
    Feature(String),
}

impl ScenarioCriterion {
    /// The CLI flag that requested this criterion.
    #[must_use]
    pub fn flag(&self) -> &'static str {
        match self {
            Self::Tag(_) => "--tag",
            Self::Behavior(_) => "--behavior",
            Self::Feature(_) => "--feature",
        }
    }

    /// The value that the criterion compares with the catalog.
    #[must_use]
    pub fn value(&self) -> &str {
        match self {
            Self::Tag(tag) => tag.as_str(),
            Self::Behavior(id) => id.as_str(),
            Self::Feature(value) => value,
        }
    }

    pub(super) fn matches(&self, feature: &str, behavior: &str, tags: &[Tag]) -> bool {
        match self {
            Self::Tag(tag) => tags.contains(tag),
            Self::Behavior(id) => behavior == id.as_str(),
            Self::Feature(name) => feature == name,
        }
    }
}

impl Display for ScenarioCriterion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {:?}", self.flag(), self.value())
    }
}

impl ScenarioFilters {
    /// Parses and deduplicates the requested criteria. Empty input means the run has no domain
    /// filters.
    ///
    /// # Errors
    /// Returns a refusal identifying the first malformed criterion.
    pub fn parse(
        tags: Vec<String>,
        behaviors: Vec<String>,
        features: Vec<String>,
    ) -> Result<Option<Self>, ScenarioFilterRefusal> {
        let tags = tags.into_iter().map(|value| {
            Tag::try_from(value)
                .map(ScenarioCriterion::Tag)
                .map_err(ScenarioFilterRefusal::Tag)
        });
        let behaviors = behaviors.into_iter().map(|value| {
            BehaviorId::try_from(value)
                .map(ScenarioCriterion::Behavior)
                .map_err(ScenarioFilterRefusal::Behavior)
        });
        let features = features.into_iter().map(ScenarioCriterion::Feature).map(Ok);
        let criteria = tags
            .chain(behaviors)
            .chain(features)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::from_ordered(criteria))
    }

    pub(super) fn from_ordered(
        criteria: impl IntoIterator<Item = ScenarioCriterion>,
    ) -> Option<Self> {
        let mut criteria = criteria.into_iter();
        let first = criteria.next()?;
        let mut remaining = Vec::new();
        for criterion in criteria {
            if criterion != first && !remaining.contains(&criterion) {
                remaining.push(criterion);
            }
        }
        Some(Self { first, remaining })
    }

    /// The distinct criteria that the run required simultaneously.
    pub fn criteria(&self) -> impl Iterator<Item = &ScenarioCriterion> {
        std::iter::once(&self.first).chain(&self.remaining)
    }

    /// Whether a scenario in `feature` with this behavior ID and these tags meets every criterion.
    pub(super) fn matches(&self, feature: &str, behavior: &str, tags: &[Tag]) -> bool {
        self.criteria()
            .all(|criterion| criterion.matches(feature, behavior, tags))
    }
}

impl Display for ScenarioFilters {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.first.fmt(formatter)?;
        for criterion in &self.remaining {
            write!(formatter, ", {criterion}")?;
        }
        Ok(())
    }
}

/// Why the requested domain filters could not select a case.
#[derive(Debug, Error)]
pub enum ScenarioFilterRefusal {
    #[error("Invalid --tag: {0}")]
    Tag(#[source] TagRefusal),
    #[error("Invalid --behavior {0}")]
    Behavior(#[source] BehaviorIdRefusal),
    #[error("No discovered scenario matches {criterion} (discovered {scenarios} scenarios)")]
    Unmatched {
        criterion: ScenarioCriterion,
        scenarios: usize,
    },
    #[error("No discovered scenario matches all of {filters} (discovered {scenarios} scenarios)")]
    NoCommonScenarios {
        filters: ScenarioFilters,
        scenarios: usize,
    },
    #[error(
        "No native tests selected by the runner match {filters} ({matching_scenarios} catalog scenarios matched)"
    )]
    NoSelectedTests {
        filters: ScenarioFilters,
        matching_scenarios: usize,
    },
}

/// The nonempty intersection of catalog matches and the runner's native selection.
pub struct ScenarioSelection {
    tests: BTreeSet<NativeTest>,
}

impl ScenarioSelection {
    /// The exact native tests to execute.
    #[must_use]
    pub fn into_tests(self) -> BTreeSet<NativeTest> {
        self.tests
    }
}

/// Evaluates domain filters across the discovered catalogs, then retains only the matching tests
/// the original runner selected. Every catalog and preexisting exclusion remains in the evidence.
///
/// # Errors
/// Returns a refusal if any filter matches nothing or their intersection selects no native test.
pub fn select_scenario_tests<'binary>(
    filters: &ScenarioFilters,
    binaries: impl IntoIterator<Item = &'binary mut BinaryEvidence>,
) -> Result<ScenarioSelection, ScenarioFilterRefusal> {
    let mut criteria: Vec<_> = filters
        .criteria()
        .map(|criterion| (criterion, false))
        .collect();
    let mut scenarios = 0;
    let mut matching_scenarios = 0;
    let mut tests = BTreeSet::new();

    for binary in binaries {
        let mut names = BTreeSet::new();
        for feature in binary
            .catalogs
            .iter()
            .flat_map(|fragment| &fragment.catalog.features)
        {
            for section in &feature.sections {
                let members = match section {
                    FeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
                    FeatureSection::Rule { scenarios, .. } => scenarios.as_slice(),
                };
                for scenario in members {
                    scenarios += 1;
                    let mut matches_all = true;
                    for (criterion, found) in &mut criteria {
                        let matches =
                            criterion.matches(&feature.name, &scenario.behavior, &scenario.tags);
                        *found |= matches;
                        matches_all &= matches;
                    }
                    if matches_all {
                        matching_scenarios += 1;
                        names.extend(scenario_native_tests(&scenario.body));
                    }
                }
            }
        }
        binary.selection.restrict_to_scenario_tests(&names);
        let id = RustBinaryId::new(&binary.id);
        tests.extend(
            binary
                .selection
                .selected_test_names()
                .map(|name| NativeTest {
                    binary: id.clone(),
                    name: name.to_owned(),
                }),
        );
    }

    if let Some((criterion, _)) = criteria.into_iter().find(|(_, found)| !found) {
        return Err(ScenarioFilterRefusal::Unmatched {
            criterion: criterion.clone(),
            scenarios,
        });
    }
    if matching_scenarios == 0 {
        return Err(ScenarioFilterRefusal::NoCommonScenarios {
            filters: filters.clone(),
            scenarios,
        });
    }
    if tests.is_empty() {
        return Err(ScenarioFilterRefusal::NoSelectedTests {
            filters: filters.clone(),
            matching_scenarios,
        });
    }
    Ok(ScenarioSelection { tests })
}

/// Lists the native test names declared by a scenario, including authored skips.
pub fn scenario_native_tests(body: &ScenarioBody) -> impl Iterator<Item = &str> {
    let (single, rows, skipped_rows): (_, &[_], &[_]) = match body {
        ScenarioBody::Written {
            cases: ScenarioCases::Single { native_test },
            ..
        }
        | ScenarioBody::Skipped {
            cases: SkippedCases::Single { native_test },
            ..
        } => (Some(native_test.as_str()), &[], &[]),
        ScenarioBody::Written {
            cases: ScenarioCases::Examples { rows },
            ..
        } => (None, rows.as_slice(), &[]),
        ScenarioBody::Skipped {
            cases: SkippedCases::Examples { rows },
            ..
        } => (None, &[], rows.as_slice()),
        ScenarioBody::ToDo => (None, &[], &[]),
    };
    single
        .into_iter()
        .chain(rows.iter().map(|row| row.native_test.as_str()))
        .chain(skipped_rows.iter().map(|row| row.native_test.as_str()))
}
