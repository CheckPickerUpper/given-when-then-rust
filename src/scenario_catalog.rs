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

#[derive(Debug, Deserialize, Serialize)]
pub struct ScenarioCatalog {
    pub features: Vec<Feature<CatalogScenario>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matchers: Vec<MatcherRegistration>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MatcherRegistration {
    pub description: MatcherDescription<String, CustomMatcherId>,
    pub position: SourcePosition,
}

#[doc(hidden)]
#[must_use]
pub fn register_matcher<Check: DescribeMatcher>(position: SourcePosition) -> MatcherRegistration {
    MatcherRegistration {
        description: Check::DESCRIPTION.map_id(CustomMatcherId::new).own_text(),
        position,
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Feature<Scenario> {
    pub name: String,
    pub sections: Vec<FeatureSection<Scenario>>,
}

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

#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogScenario {
    pub behavior: String,
    pub sentence: String,
    pub tags: Vec<Tag>,
    pub body: ScenarioBody,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioBody {
    Written {
        steps: Box<ScenarioSteps>,
        run: ScenarioRun,
        cases: ScenarioCases,
    },
    ToDo,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioRun {
    Runs,
    Skipped { reason: String },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioCases {
    Single { native_test: String },
    Examples { rows: Vec<CatalogExample> },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogExample {
    pub key: String,
    pub values: serde_json::Value,
    pub native_test: String,
    pub steps: ScenarioSteps,
}

#[derive(Debug, Error)]
pub enum CatalogRefusal {
    #[error("Cannot encode example {key:?} of {behavior:?}: {source}")]
    EncodeExample {
        behavior: &'static str,
        key: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("Cannot read a tag of {behavior:?}: {source}")]
    Tag {
        behavior: &'static str,
        #[source]
        source: TagRefusal,
    },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogFragment {
    pub module: String,
    pub catalog: ScenarioCatalog,
}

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

#[doc(hidden)]
pub const CATALOG_DIRECTORY_VARIABLE: &str = "GIVEN_WHEN_THEN_CATALOG_DIR";

#[doc(hidden)]
pub const CATALOG_TEST_NAME: &str = given_when_then_macros::catalog_test_name!();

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
