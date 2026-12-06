//! Declared Go cases and their exact native test names.

mod example_steps;
mod matcher_catalog;
mod scenario_body;

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{ScenarioRun, ScenarioSteps, Tag};
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_names::{BehaviorId, BehaviorIdRefusal};
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use self::example_steps::{GoExampleStepsRefusal, check_example_steps};
pub use self::matcher_catalog::GoMatcherCatalogRefusal;
use self::matcher_catalog::{GoMatcherEntry, read_matcher_entries};
use self::scenario_body::GoScenarioWire;
use super::matcher_catalog::{CatalogMatcher, MatcherCatalog};
use super::native_catalog::{NativeCases, NativeExample, NativeStep};
use super::run_facts::GoSelection;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GoCatalogWire {
    #[serde(default)]
    schema_version: GoCatalogSchema,
    features: Vec<GoFeature>,
    #[serde(default, deserialize_with = "read_matcher_catalog_field")]
    matchers: Option<Vec<GoMatcherEntry>>,
}

#[derive(Clone, Copy, Default)]
enum GoCatalogSchema {
    #[default]
    Examples,
    Scenarios,
    MatcherReference,
}

impl<'input> Deserialize<'input> for GoCatalogSchema {
    fn deserialize<Decoder>(decoder: Decoder) -> Result<Self, Decoder::Error>
    where
        Decoder: Deserializer<'input>,
    {
        match u64::deserialize(decoder)? {
            1 => Ok(Self::Examples),
            2 => Ok(Self::Scenarios),
            3 => Ok(Self::MatcherReference),
            version => Err(serde::de::Error::custom(format!(
                "Unsupported Go catalog schema version {version}. This renderer reads versions 1, 2 and 3"
            ))),
        }
    }
}

fn read_matcher_catalog_field<'input, Decoder>(
    decoder: Decoder,
) -> Result<Option<Vec<GoMatcherEntry>>, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    Vec::deserialize(decoder).map(Some)
}

pub(super) struct GoCatalog {
    features: Vec<GoFeature>,
    format: GoCatalogFormat,
}

enum GoCatalogFormat {
    Examples,
    Scenarios,
    MatcherReference { matchers: Vec<CatalogMatcher> },
}

#[derive(Clone, Copy)]
enum GoScenarioFormat {
    Examples,
    Scenarios,
}

impl TryFrom<GoCatalogWire> for GoCatalog {
    type Error = GoCatalogRefusal;

    fn try_from(wire: GoCatalogWire) -> Result<Self, Self::Error> {
        let format = match (wire.schema_version, wire.matchers) {
            (GoCatalogSchema::Examples, None) => GoCatalogFormat::Examples,
            (GoCatalogSchema::Scenarios, None) => GoCatalogFormat::Scenarios,
            (GoCatalogSchema::MatcherReference, Some(entries)) => {
                GoCatalogFormat::MatcherReference {
                    matchers: read_matcher_entries(entries).map_err(Box::new)?,
                }
            }
            (GoCatalogSchema::MatcherReference, None) => {
                return Err(GoCatalogRefusal::MissingMatcherCatalog);
            }
            (GoCatalogSchema::Examples | GoCatalogSchema::Scenarios, Some(entries)) => {
                return Err(GoCatalogRefusal::MatcherCatalogInLegacyVersion {
                    entries: entries.len(),
                });
            }
        };
        Ok(Self {
            features: wire.features,
            format,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct GoFeature {
    pub(super) name: String,
    pub(super) scenarios: Vec<GoScenario>,
    pub(super) rules: Vec<GoRule>,
}

#[derive(Deserialize)]
pub(super) struct GoRule {
    pub(super) name: String,
    pub(super) scenarios: Vec<GoScenario>,
}

#[derive(Deserialize)]
#[serde(try_from = "GoScenarioWire")]
pub(super) struct GoScenario {
    pub(super) package: String,
    pub(super) id: String,
    pub(super) sentence: String,
    pub(super) tags: Vec<Tag>,
    position: SourcePosition,
    pub(super) body: GoScenarioBody,
}

pub(super) enum GoScenarioBody {
    ToDo,
    Written(Box<GoWrittenScenario>),
}

pub(super) struct GoWrittenScenario {
    pub(super) test: String,
    pub(super) steps: ScenarioSteps<NativeStep>,
    pub(super) run: ScenarioRun,
    pub(super) cases: NativeCases,
}

pub(super) type GoTests<Value> = BTreeMap<String, BTreeMap<String, Value>>;

pub(super) struct CatalogCase<'catalog> {
    pub(super) address: String,
    position: &'catalog SourcePosition,
}

#[derive(Debug, Error)]
pub enum GoCatalogRefusal {
    #[error("Go catalog schema version 3 requires a matchers list")]
    MissingMatcherCatalog,
    #[error(
        "The Go catalog records {entries} matcher entries. Matcher entries require schema version 3"
    )]
    MatcherCatalogInLegacyVersion { entries: usize },
    #[error(transparent)]
    MatcherCatalog(#[from] Box<GoMatcherCatalogRefusal>),
    #[error("{field} {value:?} is invalid at {position}")]
    InvalidName {
        field: &'static str,
        value: String,
        position: SourcePosition,
    },
    #[error(
        "{field} source position {position} needs an absolute path and 1-based line and column"
    )]
    InvalidPosition {
        field: &'static str,
        position: SourcePosition,
    },
    #[error("Steps for Go example {case} at {position} disagree with its scenario: {source}")]
    ExampleSteps {
        case: ScenarioCase<String>,
        position: SourcePosition,
        #[source]
        source: Box<GoExampleStepsRefusal>,
    },
    #[error("Behavior {behavior:?} is declared at both {first} and {second}")]
    DuplicateBehavior {
        behavior: String,
        first: SourcePosition,
        second: SourcePosition,
    },
    #[error("Behavior {behavior:?} at {position} repeats scenario tag {tag:?}")]
    DuplicateTag {
        behavior: String,
        position: SourcePosition,
        tag: String,
    },
    #[error("Behavior {behavior:?} at {position} declares no examples")]
    NoExamples {
        behavior: String,
        position: SourcePosition,
    },
    #[error("Single Go scenario {behavior:?} at {position} needs catalog schema version 2")]
    SingleInExampleCatalog {
        behavior: String,
        position: SourcePosition,
    },
    #[error("Go Todo {behavior:?} at {position} needs catalog schema version 2")]
    TodoInExampleCatalog {
        behavior: String,
        position: SourcePosition,
    },
    #[error(
        "Go scenario {behavior:?} at {position} has an authored skip with reason {reason:?}. This needs catalog schema version 2"
    )]
    SkipInExampleCatalog {
        behavior: String,
        position: SourcePosition,
        reason: String,
    },
    #[error("Test {test:?} in package {package:?} is declared at both {first} and {second}")]
    DuplicateTest {
        package: String,
        test: String,
        first: SourcePosition,
        second: SourcePosition,
    },
    #[error("The catalog has no case {case}")]
    UnknownCase { case: ScenarioCase<String> },
}

impl GoCatalog {
    pub(super) fn into_report_declarations(self) -> (Vec<GoFeature>, MatcherCatalog) {
        let matcher_catalog = match self.format {
            GoCatalogFormat::Examples | GoCatalogFormat::Scenarios => MatcherCatalog::NotRecorded,
            GoCatalogFormat::MatcherReference { matchers } => MatcherCatalog::Recorded { matchers },
        };
        (self.features, matcher_catalog)
    }

    pub(super) fn scenarios(&self) -> impl Iterator<Item = (&str, &GoScenario)> {
        self.features.iter().flat_map(|feature| {
            feature
                .scenarios
                .iter()
                .chain(feature.rules.iter().flat_map(|rule| &rule.scenarios))
                .map(|scenario| (feature.name.as_str(), scenario))
        })
    }

    pub(super) fn tests(
        &self,
        selection: &GoSelection,
    ) -> Result<GoTests<CatalogCase<'_>>, GoCatalogRefusal> {
        let mut behaviors = BTreeMap::new();
        let mut tests = GoTests::new();
        let mut selected = match selection {
            GoSelection::All => true,
            GoSelection::Case { .. } => false,
        };
        let version = match &self.format {
            GoCatalogFormat::Examples => GoScenarioFormat::Examples,
            GoCatalogFormat::Scenarios | GoCatalogFormat::MatcherReference { .. } => {
                GoScenarioFormat::Scenarios
            }
        };
        for (_, scenario) in self.scenarios() {
            scenario.check_declaration(version)?;
            if let Some(first) = behaviors.insert(&scenario.id, &scenario.position) {
                return Err(GoCatalogRefusal::DuplicateBehavior {
                    behavior: scenario.id.clone(),
                    first: first.clone(),
                    second: scenario.position.clone(),
                });
            }
            let written = match &scenario.body {
                GoScenarioBody::ToDo => continue,
                GoScenarioBody::Written(written) => written,
            };
            let package = tests.entry(scenario.package.clone()).or_default();
            for (address, position) in written.case_addresses(&scenario.id) {
                match address {
                    ScenarioCase::Single { .. } => check_position("Single case", position)?,
                    ScenarioCase::Example { key, .. } => {
                        check_position("Example", position)?;
                        check_name("Example key", key, position)?;
                    }
                }
                selected |= selection.includes(address);
                let name = native_name(&written.test, address);
                let case = CatalogCase {
                    address: address.to_string(),
                    position,
                };
                if let Some(first) = package.insert(name.clone(), case) {
                    return Err(GoCatalogRefusal::DuplicateTest {
                        package: scenario.package.clone(),
                        test: name,
                        first: first.position.clone(),
                        second: position.clone(),
                    });
                }
            }
        }
        if let GoSelection::Case { behavior, key } = selection
            && !selected
        {
            return Err(GoCatalogRefusal::UnknownCase {
                case: ScenarioCase::Example {
                    behavior: behavior.clone(),
                    key: key.clone(),
                },
            });
        }
        Ok(tests)
    }
}

impl GoWrittenScenario {
    pub(super) fn source_directory(&self) -> Option<&Utf8Path> {
        self.steps.given.primary.position.file.parent()
    }

    pub(super) fn case_addresses<'catalog>(
        &'catalog self,
        behavior: &'catalog str,
    ) -> impl Iterator<Item = (ScenarioCase<&'catalog str>, &'catalog SourcePosition)> {
        let (single, examples): (_, &[_]) = match &self.cases {
            NativeCases::Single(case) => (
                Some((ScenarioCase::Single { behavior }, &case.position)),
                &[],
            ),
            NativeCases::Examples(examples) => (None, examples),
        };
        single
            .into_iter()
            .chain(examples.iter().map(move |example| {
                (
                    ScenarioCase::Example {
                        behavior,
                        key: example.key.as_str(),
                    },
                    &example.position,
                )
            }))
    }
}

impl GoScenario {
    pub(super) fn source_directory(&self) -> Option<&Utf8Path> {
        match &self.body {
            GoScenarioBody::ToDo => self.position.file.parent(),
            GoScenarioBody::Written(written) => written.source_directory(),
        }
    }

    fn check_declaration(&self, version: GoScenarioFormat) -> Result<(), GoCatalogRefusal> {
        check_position("Scenario", &self.position)?;
        check_name("Behavior ID", &self.id, &self.position)?;
        if self.package.trim().is_empty() {
            return Err(GoCatalogRefusal::InvalidName {
                field: "Package",
                value: self.package.clone(),
                position: self.position.clone(),
            });
        }
        let mut tags = BTreeSet::new();
        for tag in &self.tags {
            if !tags.insert(tag.as_str()) {
                return Err(GoCatalogRefusal::DuplicateTag {
                    behavior: self.id.clone(),
                    position: self.position.clone(),
                    tag: tag.as_str().to_owned(),
                });
            }
        }
        match (&self.body, version) {
            (GoScenarioBody::ToDo, GoScenarioFormat::Examples) => {
                Err(GoCatalogRefusal::TodoInExampleCatalog {
                    behavior: self.id.clone(),
                    position: self.position.clone(),
                })
            }
            (GoScenarioBody::ToDo, GoScenarioFormat::Scenarios) => {
                self.check_behavior_id("Todo behavior ID")
            }
            (GoScenarioBody::Written(written), version) => self.check_written(written, version),
        }
    }

    fn check_written(
        &self,
        written: &GoWrittenScenario,
        version: GoScenarioFormat,
    ) -> Result<(), GoCatalogRefusal> {
        check_name("Native test", &written.test, &self.position)?;
        match (&written.run, version) {
            (ScenarioRun::Skipped { reason }, GoScenarioFormat::Examples) => {
                return Err(GoCatalogRefusal::SkipInExampleCatalog {
                    behavior: self.id.clone(),
                    position: self.position.clone(),
                    reason: reason.clone(),
                });
            }
            (ScenarioRun::Runs, _) | (ScenarioRun::Skipped { .. }, GoScenarioFormat::Scenarios) => {
            }
        }
        for step in written.steps.ordered() {
            check_position("Step", &step.content.position)?;
        }
        match (&written.cases, version) {
            (NativeCases::Single(_), GoScenarioFormat::Examples) => {
                Err(GoCatalogRefusal::SingleInExampleCatalog {
                    behavior: self.id.clone(),
                    position: self.position.clone(),
                })
            }
            (NativeCases::Single(_), GoScenarioFormat::Scenarios) => {
                self.check_behavior_id("Single behavior ID")
            }
            (NativeCases::Examples(examples), _) => self.check_examples(examples, &written.steps),
        }
    }

    fn check_behavior_id(&self, field: &'static str) -> Result<(), GoCatalogRefusal> {
        BehaviorId::try_from(self.id.clone())
            .map(drop)
            .map_err(|refusal| match refusal {
                BehaviorIdRefusal::NotDottedLowerSnakeCase { value }
                | BehaviorIdRefusal::PathKeywordSegment { value, .. } => {
                    GoCatalogRefusal::InvalidName {
                        field,
                        value,
                        position: self.position.clone(),
                    }
                }
            })
    }

    fn check_examples(
        &self,
        examples: &[NativeExample],
        declared_steps: &ScenarioSteps<NativeStep>,
    ) -> Result<(), GoCatalogRefusal> {
        let Some(first) = examples.first() else {
            return Err(GoCatalogRefusal::NoExamples {
                behavior: self.id.clone(),
                position: self.position.clone(),
            });
        };
        for example in examples {
            let (filled, unfilled) = match (&first.steps, &example.steps) {
                (None, None) => continue,
                (Some(_), Some(steps)) => {
                    check_example_steps(declared_steps, steps)
                        .map_err(|source| example_steps_refusal(&self.id, example, source))?;
                    continue;
                }
                (Some(_), None) => (first, example),
                (None, Some(_)) => (example, first),
            };
            return Err(example_steps_refusal(
                &self.id,
                unfilled,
                Box::new(GoExampleStepsRefusal::UnfilledRow {
                    filled_key: filled.key.clone(),
                    filled_position: filled.position.clone(),
                }),
            ));
        }
        Ok(())
    }
}

fn example_steps_refusal(
    behavior: &str,
    example: &NativeExample,
    source: Box<GoExampleStepsRefusal>,
) -> GoCatalogRefusal {
    GoCatalogRefusal::ExampleSteps {
        case: ScenarioCase::Example {
            behavior: behavior.to_owned(),
            key: example.key.clone(),
        },
        position: example.position.clone(),
        source,
    }
}

fn check_position(field: &'static str, position: &SourcePosition) -> Result<(), GoCatalogRefusal> {
    if position.file.is_absolute() && position.line > 0 && position.column > 0 {
        return Ok(());
    }
    Err(GoCatalogRefusal::InvalidPosition {
        field,
        position: position.clone(),
    })
}

fn check_name(
    field: &'static str,
    name: &str,
    position: &SourcePosition,
) -> Result<(), GoCatalogRefusal> {
    if !name.is_empty() && !name.contains(['/', '\0']) && !name.contains(char::is_whitespace) {
        return Ok(());
    }
    Err(GoCatalogRefusal::InvalidName {
        field,
        value: name.to_owned(),
        position: position.clone(),
    })
}

pub(super) fn native_name(test: &str, case: ScenarioCase<&str>) -> String {
    format!("{test}/{case}")
}
