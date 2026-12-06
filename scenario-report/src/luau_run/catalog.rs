//! The catalog `oja-gwt` reads from a roblox-ts project's TypeScript source.

use std::collections::BTreeMap;

use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{ScenarioRun, ScenarioSteps, Tag};
use given_when_then::scenario_run::ScenarioCase;
use serde::Deserialize;
use thiserror::Error;

use super::kit_matchers::LuauMatcher;
use crate::luau_run_scope::LuauSources;
use crate::native_catalog::{NativeCases, NativeStep, read_native_steps};
use crate::run_facts::{LuauSelection, SelectableCase};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauCatalog {
    pub(super) features: Vec<LuauFeature>,
    pub(super) matchers: Vec<LuauMatcher>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauFeature {
    pub(super) name: String,
    pub(super) scenarios: Vec<LuauScenario>,
    pub(super) rules: Vec<LuauRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauRule {
    pub(super) name: String,
    pub(super) scenarios: Vec<LuauScenario>,
}

/// One declared behavior, the TypeScript module that declares it, and its body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauScenario {
    pub(super) module: String,
    pub(super) id: String,
    pub(super) sentence: String,
    pub(super) tags: Vec<Tag>,
    pub(super) position: SourcePosition,
    pub(super) body: LuauScenarioBody,
}

/// A scenario with its steps written, or one declared with its sentence alone.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum LuauScenarioBody {
    Written(Box<LuauWrittenScenario>),
    ToDo,
}

/// Whether the cases run or wait for a reason, the declared steps, and the single case or rows.
#[derive(Deserialize)]
pub(super) struct LuauWrittenScenario {
    pub(super) run: ScenarioRun,
    #[serde(deserialize_with = "read_native_steps")]
    pub(super) steps: ScenarioSteps<NativeStep>,
    #[serde(flatten)]
    pub(super) cases: NativeCases,
}

/// Why the catalog cannot be joined to a run.
#[derive(Debug, Error)]
pub enum LuauCatalogRefusal {
    #[error("Behavior {behavior:?} is declared at both {first} and {second}")]
    DuplicateBehavior {
        behavior: String,
        first: SourcePosition,
        second: SourcePosition,
    },
    #[error("Case {case} is declared twice in one scenario")]
    DuplicateCase { case: ScenarioCase<String> },
    #[error(
        "The run selected {selection:?}, which no written case in its scenario modules matches"
    )]
    UnknownSelection { selection: String },
}

impl LuauCatalog {
    /// Each scenario with the name of its Feature.
    fn scenarios(&self) -> impl Iterator<Item = (&str, &LuauScenario)> {
        self.features.iter().flat_map(|feature| {
            feature
                .scenarios
                .iter()
                .chain(feature.rules.iter().flat_map(|rule| &rule.scenarios))
                .map(|scenario| (feature.name.as_str(), scenario))
        })
    }

    /// Refuses a catalog that repeats a behavior or a case, or that has no case in the run's
    /// scenario modules that the run's selection takes.
    pub(super) fn check(
        &self,
        sources: &LuauSources,
        selection: &LuauSelection,
    ) -> Result<(), LuauCatalogRefusal> {
        let mut behaviors = BTreeMap::new();
        let mut selected = matches!(selection, LuauSelection::All);
        for (feature, scenario) in self.scenarios() {
            if let Some(first) = behaviors.insert(scenario.id.as_str(), &scenario.position) {
                return Err(LuauCatalogRefusal::DuplicateBehavior {
                    behavior: scenario.id.clone(),
                    first: first.clone(),
                    second: scenario.position.clone(),
                });
            }
            let mut cases = Vec::new();
            for case in scenario.case_addresses() {
                if cases.contains(&case) {
                    return Err(LuauCatalogRefusal::DuplicateCase {
                        case: owned_case(case),
                    });
                }
                let selectable = SelectableCase {
                    feature,
                    tags: &scenario.tags,
                    case,
                };
                selected |=
                    sources.includes(&scenario.module) && selection.excludes(selectable).is_none();
                cases.push(case);
            }
        }
        if selected {
            return Ok(());
        }
        Err(LuauCatalogRefusal::UnknownSelection {
            selection: format!("{selection:?}"),
        })
    }
}

impl LuauScenario {
    /// Every case the scenario declares; a to-do scenario declares none.
    pub(super) fn case_addresses(&self) -> Vec<ScenarioCase<&str>> {
        let behavior = self.id.as_str();
        match &self.body {
            LuauScenarioBody::ToDo => Vec::new(),
            LuauScenarioBody::Written(written) => match &written.cases {
                NativeCases::Single(_) => vec![ScenarioCase::Single { behavior }],
                NativeCases::Examples(examples) => examples
                    .iter()
                    .map(|example| ScenarioCase::Example {
                        behavior,
                        key: example.key.as_str(),
                    })
                    .collect(),
            },
        }
    }
}

fn owned_case(case: ScenarioCase<&str>) -> ScenarioCase<String> {
    match case {
        ScenarioCase::Single { behavior } => ScenarioCase::Single {
            behavior: behavior.to_owned(),
        },
        ScenarioCase::Example { behavior, key } => ScenarioCase::Example {
            behavior: behavior.to_owned(),
            key: key.to_owned(),
        },
    }
}
