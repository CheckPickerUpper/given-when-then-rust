//! Check a saved Go filter selection against the declared scenarios.

use std::collections::{BTreeMap, BTreeSet};

use given_when_then::scenario_run::ScenarioCase;
use thiserror::Error;

use super::super::go_catalog::{GoCatalog, GoScenarioBody};
use super::super::run_facts::{GoInvocationSelection, GoSelectedCase};
use super::super::scenario_filters::{ScenarioCriterion, ScenarioFilters};

/// Why a saved Go filter selection disagreed with its catalog.
#[derive(Debug, Error)]
pub enum GoFilterCaptureRefusal {
    #[error("A filtered Go run needs at least one criterion")]
    NoCriteria,
    #[error("Go Feature criterion {value:?} needs a nonblank name")]
    BlankFeature { value: String },
    #[error("No catalog case matches all of {filters}")]
    NoMatchingCases { filters: Box<ScenarioFilters> },
    #[error("The selected Go case {case} appears more than once")]
    DuplicateCase { case: ScenarioCase<String> },
    #[error(
        "Saved cases disagree with {filters}. Missing cases {missing:?}. Unexpected cases {unexpected:?}"
    )]
    Cases {
        filters: Box<ScenarioFilters>,
        missing: Vec<String>,
        unexpected: Vec<String>,
    },
}

pub(super) fn read_filter_selection(
    criteria: Vec<ScenarioCriterion>,
    cases: Vec<GoSelectedCase>,
    catalog: &GoCatalog,
) -> Result<(GoInvocationSelection, BTreeSet<&str>), GoFilterCaptureRefusal> {
    for criterion in &criteria {
        if let ScenarioCriterion::Feature(value) = criterion
            && value.trim().is_empty()
        {
            return Err(GoFilterCaptureRefusal::BlankFeature {
                value: value.clone(),
            });
        }
    }
    let Some(filters) = ScenarioFilters::from_ordered(criteria) else {
        return Err(GoFilterCaptureRefusal::NoCriteria);
    };
    let expected = catalog_filter_cases(catalog, &filters);
    let mut selected = BTreeSet::new();
    for case in &cases {
        let address = case.case();
        if !selected.insert(address) {
            return Err(GoFilterCaptureRefusal::DuplicateCase {
                case: address.into(),
            });
        }
    }
    if expected.is_empty() && selected.is_empty() {
        return Err(GoFilterCaptureRefusal::NoMatchingCases {
            filters: Box::new(filters),
        });
    }
    let missing: Vec<_> = expected
        .keys()
        .filter(|address| !selected.contains(*address))
        .map(ToString::to_string)
        .collect();
    let unexpected: Vec<_> = selected
        .iter()
        .filter(|address| !expected.contains_key(*address))
        .map(ToString::to_string)
        .collect();
    if !missing.is_empty() || !unexpected.is_empty() {
        return Err(GoFilterCaptureRefusal::Cases {
            filters: Box::new(filters),
            missing,
            unexpected,
        });
    }
    let packages = expected.values().copied().collect();
    Ok((GoInvocationSelection::Filters { filters, cases }, packages))
}

fn catalog_filter_cases<'catalog>(
    catalog: &'catalog GoCatalog,
    filters: &ScenarioFilters,
) -> BTreeMap<ScenarioCase<&'catalog str>, &'catalog str> {
    catalog
        .scenarios()
        .filter(|(feature, scenario)| filters.matches(feature, &scenario.id, &scenario.tags))
        .filter_map(|(_, scenario)| match &scenario.body {
            GoScenarioBody::ToDo => None,
            GoScenarioBody::Written(written) => Some((scenario, written)),
        })
        .flat_map(|(scenario, written)| {
            written
                .case_addresses(&scenario.id)
                .map(|(case, _)| (case, scenario.package.as_str()))
        })
        .collect()
}
