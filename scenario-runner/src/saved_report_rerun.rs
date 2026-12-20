use std::fmt;
use std::fs;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::ScenarioCase;
use nextest_metadata::RustBinaryId;
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use thiserror::Error;

use crate::rust_metadata::{CargoRunner, ManifestReplay, RustRunMetadata, saved_rerun_arguments};

const REPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug)]
pub(crate) struct RerunTarget {
    pub(crate) case: ScenarioCase<String>,
    pub(crate) binary: RustBinaryId,
    pub(crate) native_test: String,
}

#[derive(Debug)]
pub(crate) struct SavedCaseLocation {
    pub(crate) feature: String,
    pub(crate) rule: Option<String>,
    pub(crate) scenario: String,
}

impl fmt::Display for SavedCaseLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Feature {:?}", self.feature)?;
        if let Some(rule) = &self.rule {
            write!(formatter, " / Rule {rule:?}")?;
        }
        write!(formatter, " / {:?}", self.scenario)
    }
}

pub(crate) struct ResolvedSavedRerun {
    pub(crate) runner_kind: CargoRunner,
    pub(crate) saved_arguments: Vec<String>,
    pub(crate) manifest: ManifestReplay,
    pub(crate) target: RerunTarget,
}

#[derive(Debug, Error)]
pub(crate) enum SavedReportRefusal {
    #[error("Cannot read saved report {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode saved report {path}: {source}")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("The saved report {path} has no schema_version field")]
    MissingVersion { path: Utf8PathBuf },
    #[error("Cannot open {path}: unsupported schema_version {version} (expected 1)")]
    UnsupportedVersion { path: Utf8PathBuf, version: u32 },
    #[error(
        "Saved report {path} is for {language} ({runner}), not Rust. Use that language's runner to rerun its cases."
    )]
    NonRustReport {
        path: Utf8PathBuf,
        language: String,
        runner: String,
    },
    #[error("Saved report {path} has no Rust runner metadata")]
    MissingRustMetadata { path: Utf8PathBuf },
    #[error("Cannot decode Rust runner metadata in {path}: {source}")]
    InvalidRustMetadata {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("The saved report has no case {key:?}")]
    Unknown { key: String },
    #[error("The saved report has multiple cases named {key:?}: {}", format_locations(.locations))]
    Ambiguous {
        key: String,
        locations: Vec<SavedCaseLocation>,
    },
    #[error("Case {key:?} in {location} is still To do and has no native test")]
    ToDo {
        key: String,
        location: SavedCaseLocation,
    },
    #[error("Case {key:?} in {location} was skipped by its author")]
    AuthoredSkip {
        key: String,
        location: SavedCaseLocation,
    },
    #[error("Case {key:?} in {location} has no test binary or native test name")]
    NoNativeTest {
        key: String,
        location: SavedCaseLocation,
    },
}

enum SchemaVersionField {
    Missing,
    Present { version: u32 },
}

#[derive(Deserialize)]
struct SchemaHeader {
    #[serde(
        default = "missing_schema_version",
        deserialize_with = "deserialize_schema_version"
    )]
    schema_version: SchemaVersionField,
}

fn missing_schema_version() -> SchemaVersionField {
    SchemaVersionField::Missing
}

fn deserialize_schema_version<'input, Decoder>(
    deserializer: Decoder,
) -> Result<SchemaVersionField, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    u32::deserialize(deserializer).map(|version| SchemaVersionField::Present { version })
}

struct SchemaObjectVisitor;

impl<'input> Visitor<'input> for SchemaObjectVisitor {
    type Value = SchemaHeader;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object with a schema_version field")
    }

    fn visit_map<Map>(self, map: Map) -> Result<Self::Value, Map::Error>
    where
        Map: MapAccess<'input>,
    {
        SchemaHeader::deserialize(MapAccessDeserializer::new(map))
    }
}

fn read_schema_version(bytes: &[u8]) -> Result<SchemaVersionField, serde_json::Error> {
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let header = (&mut decoder).deserialize_map(SchemaObjectVisitor)?;
    decoder.end()?;
    Ok(header.schema_version)
}

#[derive(Deserialize)]
struct SavedReport {
    run: SavedReportRun,
    features: Vec<SavedFeature>,
}

#[derive(Deserialize)]
struct SavedReportRun {
    runner: SavedRunnerInfo,
}

#[derive(Deserialize)]
struct SavedRunnerInfo {
    name: String,
    #[serde(default = "Vec::new")]
    arguments: Vec<String>,
    language: String,
    #[serde(default = "null_json_value")]
    metadata: Value,
}

fn null_json_value() -> Value {
    Value::Null
}

#[derive(Deserialize)]
struct SavedFeature {
    name: String,
    sections: Vec<SavedFeatureSection>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedFeatureSection {
    Scenario {
        scenario: SavedScenario,
    },
    Rule {
        name: String,
        scenarios: Vec<SavedScenario>,
    },
}

#[derive(Deserialize)]
struct SavedScenario {
    behavior: String,
    sentence: String,
    #[serde(default)]
    unit: String,
    body: SavedScenarioBody,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedScenarioBody {
    ToDo,
    Cases(Box<SavedScenarioCases>),
}

#[derive(Deserialize)]
struct SavedScenarioCases {
    cases: SavedCaseSet,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCaseSet {
    Single { case: Box<SavedReportCase> },
    Examples { rows: Vec<SavedExampleCase> },
}

#[derive(Deserialize)]
struct SavedExampleCase {
    key: String,
    case: SavedReportCase,
}

#[derive(Deserialize)]
struct SavedReportCase {
    native_name: String,
    outcome: SavedCaseOutcome,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCaseOutcome {
    NotRun {
        #[serde(default)]
        authored_skip: bool,
    },
    Ran {},
    Incomplete {},
}

struct MatchedCase {
    location: SavedCaseLocation,
    entry: MatchedCaseEntry,
}

enum MatchedCaseEntry {
    ToDo,
    AuthoredSkip,
    Runnable {
        case: ScenarioCase<String>,
        unit: String,
        native_name: String,
    },
}

pub(crate) fn load_saved_rerun(
    path: &Utf8Path,
    requested_case: &str,
) -> Result<ResolvedSavedRerun, SavedReportRefusal> {
    let bytes = fs::read(path).map_err(|source| SavedReportRefusal::Read {
        path: path.to_owned(),
        source,
    })?;
    let version =
        match read_schema_version(&bytes).map_err(|source| SavedReportRefusal::Decode {
            path: path.to_owned(),
            source,
        })? {
            SchemaVersionField::Missing => {
                return Err(SavedReportRefusal::MissingVersion {
                    path: path.to_owned(),
                });
            }
            SchemaVersionField::Present { version } => version,
        };
    if version != REPORT_SCHEMA_VERSION {
        return Err(SavedReportRefusal::UnsupportedVersion {
            path: path.to_owned(),
            version,
        });
    }
    let report: SavedReport =
        serde_json::from_slice(&bytes).map_err(|source| SavedReportRefusal::Decode {
            path: path.to_owned(),
            source,
        })?;
    if report.run.runner.language != "rust" {
        return Err(SavedReportRefusal::NonRustReport {
            path: path.to_owned(),
            language: report.run.runner.language,
            runner: report.run.runner.name,
        });
    }
    if report.run.runner.metadata.is_null() {
        return Err(SavedReportRefusal::MissingRustMetadata {
            path: path.to_owned(),
        });
    }
    let metadata: RustRunMetadata =
        serde_json::from_value(report.run.runner.metadata).map_err(|source| {
            SavedReportRefusal::InvalidRustMetadata {
                path: path.to_owned(),
                source,
            }
        })?;
    let target = resolve_rerun_target(&report.features, requested_case)?;
    let arguments =
        saved_rerun_arguments(&report.run.runner.arguments, &metadata, &target.binary).to_vec();
    Ok(ResolvedSavedRerun {
        runner_kind: metadata.runner_kind,
        saved_arguments: arguments,
        manifest: metadata.manifest,
        target,
    })
}

fn resolve_rerun_target(
    features: &[SavedFeature],
    requested_case: &str,
) -> Result<RerunTarget, SavedReportRefusal> {
    let mut matches = Vec::new();
    for feature in features {
        for section in &feature.sections {
            match section {
                SavedFeatureSection::Scenario { scenario } => {
                    collect_scenario_matches(
                        ScenarioSection {
                            feature: &feature.name,
                            rule: None,
                        },
                        scenario,
                        requested_case,
                        &mut matches,
                    );
                }
                SavedFeatureSection::Rule { name, scenarios } => {
                    for scenario in scenarios {
                        collect_scenario_matches(
                            ScenarioSection {
                                feature: &feature.name,
                                rule: Some(name.as_str()),
                            },
                            scenario,
                            requested_case,
                            &mut matches,
                        );
                    }
                }
            }
        }
    }
    let mut found = matches.into_iter();
    let Some(first) = found.next() else {
        return Err(SavedReportRefusal::Unknown {
            key: requested_case.to_owned(),
        });
    };
    if let Some(second) = found.next() {
        let locations = [first, second]
            .into_iter()
            .chain(found)
            .map(|matched| matched.location)
            .collect();
        return Err(SavedReportRefusal::Ambiguous {
            key: requested_case.to_owned(),
            locations,
        });
    }
    match first.entry {
        MatchedCaseEntry::ToDo => Err(SavedReportRefusal::ToDo {
            key: requested_case.to_owned(),
            location: first.location,
        }),
        MatchedCaseEntry::AuthoredSkip => Err(SavedReportRefusal::AuthoredSkip {
            key: requested_case.to_owned(),
            location: first.location,
        }),
        MatchedCaseEntry::Runnable {
            case,
            unit,
            native_name,
        } => {
            if unit.is_empty() || native_name.is_empty() {
                return Err(SavedReportRefusal::NoNativeTest {
                    key: requested_case.to_owned(),
                    location: first.location,
                });
            }
            Ok(RerunTarget {
                case,
                binary: RustBinaryId::new(&unit),
                native_test: native_name,
            })
        }
    }
}

#[derive(Clone, Copy)]
struct ScenarioSection<'report> {
    feature: &'report str,
    rule: Option<&'report str>,
}

fn collect_scenario_matches(
    section: ScenarioSection<'_>,
    scenario: &SavedScenario,
    requested_case: &str,
    matches: &mut Vec<MatchedCase>,
) {
    let make_location = || SavedCaseLocation {
        feature: section.feature.to_owned(),
        rule: section.rule.map(str::to_owned),
        scenario: scenario.sentence.clone(),
    };
    match &scenario.body {
        SavedScenarioBody::ToDo => {
            if scenario.behavior == requested_case {
                matches.push(MatchedCase {
                    location: make_location(),
                    entry: MatchedCaseEntry::ToDo,
                });
            }
        }
        SavedScenarioBody::Cases(written) => match &written.cases {
            SavedCaseSet::Single { case } => {
                if scenario.behavior == requested_case {
                    let identity = ScenarioCase::Single {
                        behavior: scenario.behavior.clone(),
                    };
                    matches.push(MatchedCase {
                        location: make_location(),
                        entry: classify_saved_case(identity, &scenario.unit, case),
                    });
                }
            }
            SavedCaseSet::Examples { rows } => {
                for row in rows {
                    let address = format!("{}/{}", scenario.behavior, row.key);
                    if address == requested_case {
                        let identity = ScenarioCase::Example {
                            behavior: scenario.behavior.clone(),
                            key: row.key.clone(),
                        };
                        matches.push(MatchedCase {
                            location: make_location(),
                            entry: classify_saved_case(identity, &scenario.unit, &row.case),
                        });
                    }
                }
            }
        },
    }
}

fn classify_saved_case(
    case: ScenarioCase<String>,
    unit: &str,
    saved: &SavedReportCase,
) -> MatchedCaseEntry {
    match saved.outcome {
        SavedCaseOutcome::NotRun {
            authored_skip: true,
        } => MatchedCaseEntry::AuthoredSkip,
        SavedCaseOutcome::NotRun {
            authored_skip: false,
        }
        | SavedCaseOutcome::Ran {}
        | SavedCaseOutcome::Incomplete {} => MatchedCaseEntry::Runnable {
            case,
            unit: unit.to_owned(),
            native_name: saved.native_name.clone(),
        },
    }
}

fn format_locations(locations: &[SavedCaseLocation]) -> String {
    locations
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
