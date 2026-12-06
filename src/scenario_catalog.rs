//! The scenarios a `scenarios!` declaration generates, in declaration order.

use std::path::PathBuf;

pub use given_when_then_names::steps::{
    AdditionalStep, AdditionalStepLabel, AddressedStep, LaterPhases, PhaseSteps, ScenarioSteps,
    StepLabel, UndeclaredStep, UnresolvedStep,
};
pub use given_when_then_names::{BehaviorId, BehaviorIdRefusal, Tag, TagRefusal};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::json_file::{JsonFileFailure, publish_json_file};
use crate::matchers::{CustomMatcherId, DescribeMatcher, MatcherDescription};
use crate::panic_location::SourcePosition;

/// Every Feature of one `scenarios!` declaration.
#[derive(Debug, Deserialize, Serialize)]
pub struct ScenarioCatalog {
    pub features: Vec<Feature<CatalogScenario>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matchers: Vec<MatcherRegistration>,
}

/// An explicitly declared custom matcher and where it was registered.
#[derive(Debug, Deserialize, Serialize)]
pub struct MatcherRegistration {
    pub description: MatcherDescription<String, CustomMatcherId>,
    pub position: SourcePosition,
}

/// Reads a registered matcher's description from its type alone.
#[doc(hidden)]
#[must_use]
pub fn register_matcher<Check: DescribeMatcher>(position: SourcePosition) -> MatcherRegistration {
    MatcherRegistration {
        description: Check::DESCRIPTION.map_id(CustomMatcherId::new).own_text(),
        position,
    }
}

/// A Feature and its scenarios, directly or under its Rules, in declaration order.
#[derive(Debug, Deserialize, Serialize)]
pub struct Feature<Scenario> {
    pub name: String,
    pub sections: Vec<FeatureSection<Scenario>>,
}

/// One scenario declared directly in a Feature, or one Rule and its scenarios.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FeatureSection<Scenario> {
    Scenario {
        scenario: Scenario,
    },
    Rule {
        name: String,
        scenarios: Vec<Scenario>,
    },
}

impl<Scenario> FeatureSection<Scenario> {
    /// The same section with each scenario replaced, stopping at the first refusal.
    ///
    /// # Errors
    /// Returns the first refusal `map` returns.
    pub fn try_map<Mapped, Refusal>(
        self,
        mut map: impl FnMut(Scenario) -> Result<Mapped, Refusal>,
    ) -> Result<FeatureSection<Mapped>, Refusal> {
        Ok(match self {
            Self::Scenario { scenario } => FeatureSection::Scenario {
                scenario: map(scenario)?,
            },
            Self::Rule { name, scenarios } => FeatureSection::Rule {
                name,
                scenarios: scenarios.into_iter().map(map).collect::<Result<_, _>>()?,
            },
        })
    }
}

/// A declared scenario: its behavior ID, its sentence, and its steps unless it is still to do.
#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogScenario {
    pub behavior: String,
    pub sentence: String,
    pub tags: Vec<Tag>,
    pub body: ScenarioBody,
}

/// A scenario with its steps written and a native test per case, or one still to do, which has
/// no steps and no test.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioBody {
    Written {
        steps: Box<ScenarioSteps>,
        run: ScenarioRun,
        cases: ScenarioCases,
    },
    /// An authored skip declared without a step body.
    Skipped {
        reason: String,
        cases: SkippedCases,
    },
    ToDo,
}

/// Native case declarations for a scenario whose author skipped every step.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkippedCases {
    Single { native_test: String },
    Examples { rows: Vec<SkippedExample> },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SkippedExample {
    pub key: String,
    pub native_test: String,
    pub values: serde_json::Value,
}

/// Whether a written scenario's native tests run, or are ignored for the reason its author gave.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioRun {
    Runs,
    Skipped { reason: String },
}

/// Whether a scenario runs as one native test or as one per example.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioCases {
    Single { native_test: String },
    Examples { rows: Vec<CatalogExample> },
}

/// A named example, its values as JSON, its filled step sentences, and its native test.
#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogExample {
    pub key: String,
    pub values: serde_json::Value,
    pub native_test: String,
    pub steps: ScenarioSteps,
}

/// Why a scenario catalog could not be built.
#[derive(Debug, Error)]
pub enum CatalogRefusal {
    /// A typed example could not be represented in JSON.
    #[error("Cannot encode example {key:?} of {behavior:?}: {source}")]
    EncodeExample {
        behavior: &'static str,
        key: &'static str,
        #[source]
        source: serde_json::Error,
    },
    /// A declared tag is not a tag. The macro parses every tag first, so this names a macro that
    /// emitted text it did not parse.
    #[error("Cannot read a tag of {behavior:?}: {source}")]
    Tag {
        behavior: &'static str,
        #[source]
        source: TagRefusal,
    },
}

/// The catalog of one module, as its catalog test saves it for the run.
#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogFragment {
    pub module: String,
    pub catalog: ScenarioCatalog,
}

/// The catalog test of a module could not build or save its catalog.
#[doc(hidden)]
#[derive(Debug, Error)]
#[error("Cannot record the scenario catalog of {module}: {failure}")]
pub struct CatalogRecordRefusal {
    module: &'static str,
    #[source]
    failure: CatalogRecordFailure,
}

#[derive(Debug, Error)]
enum CatalogRecordFailure {
    #[error(transparent)]
    Build(CatalogRefusal),
    #[error(transparent)]
    Save(JsonFileFailure),
}

/// The environment variable that names the directory a catalog test saves its catalog in.
#[doc(hidden)]
pub const CATALOG_DIRECTORY_VARIABLE: &str = "GIVEN_WHEN_THEN_CATALOG_DIR";

/// The name of the ignored test that `scenarios!` generates to save a module's catalog.
#[doc(hidden)]
pub const CATALOG_TEST_NAME: &str = given_when_then_macros::catalog_test_name!();

/// Saves the module's catalog as a new JSON file in [`CATALOG_DIRECTORY_VARIABLE`],
/// and only builds it when that variable is unset. Runs no scenario step.
///
/// # Errors
/// Returns a refusal naming the module if the catalog cannot be built or saved.
#[doc(hidden)]
pub fn record_catalog(
    module: &'static str,
    catalog: Result<ScenarioCatalog, CatalogRefusal>,
) -> Result<(), CatalogRecordRefusal> {
    let catalog = catalog.map_err(|source| CatalogRecordRefusal {
        module,
        failure: CatalogRecordFailure::Build(source),
    })?;
    let Some(directory) = std::env::var_os(CATALOG_DIRECTORY_VARIABLE).map(PathBuf::from) else {
        return Ok(());
    };
    let fragment = CatalogFragment {
        module: module.to_owned(),
        catalog,
    };
    publish_json_file(&directory, "catalog-", &fragment).map_err(|source| CatalogRecordRefusal {
        module,
        failure: CatalogRecordFailure::Save(source),
    })
}

/// Builds the native test name libtest lists from the test's enclosing `module_path!()` and
/// the probe module's `module_path!()` whose final segment is the test function's identifier.
#[doc(hidden)]
#[must_use]
pub fn native_test_name(module_path: &str, leaf_module_path: &str) -> String {
    let module = module_path
        .split_once("::")
        .map_or(module_path, |(_, rest)| rest);
    let leaf = leaf_module_path
        .rsplit_once("::")
        .map_or(leaf_module_path, |(_, name)| name);
    format!("{module}::{leaf}")
}

/// The tags of one scenario, from the text the macro parsed them from.
///
/// # Errors
///
/// Returns a refusal naming the scenario if a text is not a tag.
#[doc(hidden)]
pub fn catalog_tags(
    behavior: &'static str,
    tags: &[&'static str],
) -> Result<Vec<Tag>, CatalogRefusal> {
    tags.iter()
        .map(|&tag| {
            Tag::try_from(tag.to_owned()).map_err(|source| CatalogRefusal::Tag { behavior, source })
        })
        .collect()
}

/// Encodes the typed values used in the generated test.
///
/// # Errors
///
/// Returns a refusal naming the scenario and example if JSON encoding fails.
#[doc(hidden)]
pub fn encode_example<T: Serialize>(
    behavior: &'static str,
    key: &'static str,
    native_test: String,
    values: &T,
    steps: ScenarioSteps,
) -> Result<CatalogExample, CatalogRefusal> {
    let values = serde_json::to_value(values).map_err(|source| CatalogRefusal::EncodeExample {
        behavior,
        key,
        source,
    })?;
    Ok(CatalogExample {
        key: key.to_owned(),
        values,
        native_test,
        steps,
    })
}
