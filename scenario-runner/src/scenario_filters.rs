use std::collections::BTreeSet;
use std::fmt::{self, Display};

use given_when_then::scenario_catalog::{FeatureSection, ScenarioBody, ScenarioCases};
use given_when_then_names::{BehaviorId, BehaviorIdRefusal, Tag, TagRefusal};
use nextest_metadata::RustBinaryId;
use thiserror::Error;

use crate::catalog_tests::BinaryEvidence;
use crate::run_input_wire::AppliedFilters;
use crate::test_selection::NativeTest;

#[derive(Clone, Debug)]
pub(crate) struct ScenarioFilters {
    first: ScenarioCriterion,
    remaining: Vec<ScenarioCriterion>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ScenarioCriterion {
    Tag(Tag),
    Behavior(BehaviorId),
    Feature(String),
}

pub(crate) struct RawFilterInput {
    pub(crate) tags: Vec<String>,
    pub(crate) behaviors: Vec<String>,
    pub(crate) features: Vec<String>,
}

struct ScenarioTarget<'scenario> {
    feature: &'scenario str,
    behavior: &'scenario str,
    tags: &'scenario [Tag],
}

fn criterion_flag(criterion: &ScenarioCriterion) -> &'static str {
    match criterion {
        ScenarioCriterion::Tag(_) => "--tag",
        ScenarioCriterion::Behavior(_) => "--behavior",
        ScenarioCriterion::Feature(_) => "--feature",
    }
}

fn criterion_value(criterion: &ScenarioCriterion) -> &str {
    match criterion {
        ScenarioCriterion::Tag(tag) => tag.as_str(),
        ScenarioCriterion::Behavior(id) => id.as_str(),
        ScenarioCriterion::Feature(value) => value,
    }
}

fn criterion_matches(criterion: &ScenarioCriterion, target: &ScenarioTarget<'_>) -> bool {
    match criterion {
        ScenarioCriterion::Tag(tag) => target.tags.contains(tag),
        ScenarioCriterion::Behavior(id) => target.behavior == id.as_str(),
        ScenarioCriterion::Feature(name) => target.feature == name,
    }
}

impl Display for ScenarioCriterion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} {:?}",
            criterion_flag(self),
            criterion_value(self)
        )
    }
}

impl ScenarioFilters {
    pub(crate) fn parse(input: RawFilterInput) -> Result<Option<Self>, ScenarioFilterRefusal> {
        let mut criteria = Vec::new();
        for value in input.tags {
            let tag = Tag::try_from(value).map_err(ScenarioFilterRefusal::Tag)?;
            criteria.push(ScenarioCriterion::Tag(tag));
        }
        for value in input.behaviors {
            let behavior = BehaviorId::try_from(value).map_err(ScenarioFilterRefusal::Behavior)?;
            criteria.push(ScenarioCriterion::Behavior(behavior));
        }
        for feature in input.features {
            if feature.is_empty() {
                return Err(ScenarioFilterRefusal::EmptyFeature);
            }
            criteria.push(ScenarioCriterion::Feature(feature));
        }
        Ok(from_ordered_criteria(criteria))
    }

    pub(crate) fn criteria(&self) -> impl Iterator<Item = &ScenarioCriterion> {
        std::iter::once(&self.first).chain(&self.remaining)
    }
}

#[must_use]
pub(crate) fn applied_filters(filters: &ScenarioFilters) -> AppliedFilters {
    let mut tags = Vec::new();
    let mut behaviors = Vec::new();
    let mut features = Vec::new();
    for criterion in filters.criteria() {
        match criterion {
            ScenarioCriterion::Tag(tag) => tags.push(tag.as_str().to_owned()),
            ScenarioCriterion::Behavior(id) => behaviors.push(id.as_str().to_owned()),
            ScenarioCriterion::Feature(name) => features.push(name.clone()),
        }
    }
    AppliedFilters {
        tags,
        behaviors,
        features,
    }
}

fn from_ordered_criteria(
    criteria: impl IntoIterator<Item = ScenarioCriterion>,
) -> Option<ScenarioFilters> {
    let mut iterator = criteria.into_iter();
    let first = iterator.next()?;
    let mut remaining = Vec::new();
    for criterion in iterator {
        if criterion != first && !remaining.contains(&criterion) {
            remaining.push(criterion);
        }
    }
    Some(ScenarioFilters { first, remaining })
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

#[derive(Debug, Error)]
pub(crate) enum ScenarioFilterRefusal {
    #[error("Invalid --tag: {0}")]
    Tag(#[source] TagRefusal),
    #[error("Invalid --behavior {0}")]
    Behavior(#[source] BehaviorIdRefusal),
    #[error("Invalid --feature: feature name cannot be empty")]
    EmptyFeature,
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

pub(crate) struct ScenarioSelection {
    tests: BTreeSet<NativeTest>,
}

impl ScenarioSelection {
    #[must_use]
    pub(crate) fn into_tests(self) -> BTreeSet<NativeTest> {
        self.tests
    }
}

pub(crate) fn select_scenario_tests<'binary>(
    filters: &ScenarioFilters,
    binaries: impl IntoIterator<Item = &'binary mut BinaryEvidence>,
) -> Result<ScenarioSelection, ScenarioFilterRefusal> {
    let mut criteria: Vec<_> = filters
        .criteria()
        .map(|criterion| (criterion, false))
        .collect();
    let mut scenarios = 0_usize;
    let mut matching_scenarios = 0_usize;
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
                    let target = ScenarioTarget {
                        feature: &feature.name,
                        behavior: &scenario.behavior,
                        tags: &scenario.tags,
                    };
                    for (criterion, found) in &mut criteria {
                        let matched = criterion_matches(criterion, &target);
                        *found |= matched;
                        matches_all &= matched;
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

fn scenario_native_tests(body: &ScenarioBody) -> impl Iterator<Item = &str> {
    let (single, rows): (_, &[_]) = match body {
        ScenarioBody::Written {
            cases: ScenarioCases::Single { native_test },
            ..
        } => (Some(native_test.as_str()), &[]),
        ScenarioBody::Written {
            cases: ScenarioCases::Examples { rows },
            ..
        } => (None, rows.as_slice()),
        ScenarioBody::ToDo => (None, &[]),
    };
    single
        .into_iter()
        .chain(rows.iter().map(|row| row.native_test.as_str()))
}
