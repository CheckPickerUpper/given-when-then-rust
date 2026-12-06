//! Import the run directory written by `oja-gwt test` for a roblox-ts project into the report
//! used by both renderers.

mod catalog;
mod events;
mod join;
pub(crate) mod kit_matchers;
mod line_map;
mod run_file;

use std::fs;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::RecordedStep;
use given_when_then_names::steps::RecordedStepRefusal;
use thiserror::Error;

use self::catalog::LuauCatalog;
pub use self::catalog::LuauCatalogRefusal;
use self::events::LuauEvents;
pub use self::events::LuauStreamRefusal;
use self::join::LuauReportJoin;
use self::kit_matchers::kit_matcher_catalog;
use self::line_map::{LineMap, LineMapFile};
use self::run_file::{LuauRun, StagesFile};
use super::native_case_events::{NativeEventRefusal, NativeStepsRefusal};
use super::report_settings::ReportSettings;
use super::run_facts::{
    DiscoveryEvidence, LuauRunOutput, LuauRunScope, ManifestReplay, RunFacts, RunIdentity,
    RunScope, TestRunner,
};
use super::run_report::RunReport;
use super::test_selection::Exclusion;

const RUN_FILE: &str = "luau-run.json";
/// The run's one catalog, in the folder where a Rust run keeps one catalog per test binary.
const CATALOG_FILE: &str = "catalogs/catalog.json";
const STREAM_FILE: &str = "lune.stdout";
const STDERR_FILE: &str = "lune.stderr";
const LINE_MAP_FILE: &str = "line-map.json";
const STAGES_FILE: &str = "stages.json";
const SCHEMA_VERSION: u64 = 1;

/// Why the files saved by `oja-gwt test` could not establish a report.
#[derive(Debug, Error)]
pub enum LuauRunRefusal {
    #[error("Cannot read roblox-ts run artifact {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode roblox-ts run artifact {path}: {source}")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "roblox-ts run artifact {path} uses schema version {version}. This renderer reads version 1."
    )]
    Version { path: Utf8PathBuf, version: u64 },
    #[error("roblox-ts run artifact {path} has a non-absolute workspace {workspace:?}")]
    Workspace {
        path: Utf8PathBuf,
        workspace: Utf8PathBuf,
    },
    #[error("Cannot use {path:?} as a roblox-ts run directory with a name")]
    RunName { path: Utf8PathBuf },
    #[error("Invalid roblox-ts catalog {path}: {source}")]
    Catalog {
        path: Utf8PathBuf,
        #[source]
        source: Box<LuauCatalogRefusal>,
    },
    #[error(transparent)]
    Stream(#[from] LuauStreamRefusal),
    #[error("Invalid step evidence in {path} for case {case}: {source}")]
    Steps {
        path: Utf8PathBuf,
        case: String,
        #[source]
        source: Box<NativeStepsRefusal>,
    },
    #[error("Invalid failed-check step in {path} at line {line} for case {case}: {source}")]
    CheckStep {
        path: Utf8PathBuf,
        case: String,
        line: usize,
        #[source]
        source: Box<NativeEventRefusal>,
    },
    #[error("Invalid expected-to-fail step in {path} for case {case}: {source}")]
    ExpectationStep {
        path: Utf8PathBuf,
        case: String,
        #[source]
        source: Box<NativeEventRefusal>,
    },
    #[error(
        "{path} line {line} places case {case}'s expected-to-fail check in {step}, which is not a Then step"
    )]
    ExpectationOutsideThen {
        path: Utf8PathBuf,
        case: String,
        line: usize,
        step: RecordedStep,
    },
    #[error("{path} has events for case {case}, which the run did not run: {exclusion}")]
    ExcludedCaseRan {
        path: Utf8PathBuf,
        case: String,
        exclusion: Exclusion,
    },
    #[error("{path} interrupts case {case} and also records its result on line {line}")]
    InterruptedCaseFinished {
        path: Utf8PathBuf,
        case: String,
        line: usize,
    },
    #[error("{path} line {line} interrupts case {case} in a step it cannot name: {source}")]
    InterruptedStep {
        path: Utf8PathBuf,
        case: String,
        line: usize,
        #[source]
        source: Box<RecordedStepRefusal>,
    },
    #[error("{path} has events for case {case}, which the catalog does not declare")]
    UndeclaredCase { path: Utf8PathBuf, case: String },
    #[error("{path} records that {module} failed to load, and the catalog declares no such module")]
    UndeclaredModule { path: Utf8PathBuf, module: String },
    #[error("{path} records that {module} failed to load, and also has events for its case {case}")]
    LoadFailedCaseRan {
        path: Utf8PathBuf,
        module: String,
        case: String,
    },
    #[error(
        "{path} says case {case} finished {result} on line {line}, but its steps stopped: {progress:?}"
    )]
    ConflictingResult {
        path: Utf8PathBuf,
        case: String,
        result: &'static str,
        line: usize,
        progress: String,
    },
    #[error("{path} judges case {case} flaky, but its last attempt did not pass")]
    FlakyWithoutPass { path: Utf8PathBuf, case: String },
    #[error("{path} retried case {case}, but an attempt before its last one did not fail")]
    RetryAfterPass { path: Utf8PathBuf, case: String },
    #[error("{path} has case {case} pass on a retry and records no flaky verdict for it")]
    MissingFlakyVerdict { path: Utf8PathBuf, case: String },
}

/// A run directory `oja-gwt test` saved, whose `luau-run.json` names the project it ran, read
/// before the rest so the project's report settings can be read first.
pub struct LuauRunDirectory {
    directory: Utf8PathBuf,
    id: String,
    run: LuauRun,
}

/// Reads the run facts of the directory `oja-gwt test` saved.
///
/// # Errors
/// Returns the artifact and cause if `luau-run.json` is unreadable, has another schema version or
/// names a relative project directory.
pub fn read_luau_run_directory(directory: &Utf8Path) -> Result<LuauRunDirectory, LuauRunRefusal> {
    let id = directory
        .file_name()
        .ok_or_else(|| LuauRunRefusal::RunName {
            path: directory.to_owned(),
        })?
        .to_owned();
    let run_path = directory.join(RUN_FILE);
    let run: LuauRun = read_versioned(&run_path, |run: &LuauRun| run.schema_version)?;
    if !run.workspace.is_absolute() {
        return Err(LuauRunRefusal::Workspace {
            path: run_path,
            workspace: run.workspace,
        });
    }
    Ok(LuauRunDirectory {
        directory: directory.to_owned(),
        id,
        run,
    })
}

impl LuauRunDirectory {
    /// The absolute directory of the project the run tested.
    #[must_use]
    pub fn workspace(&self) -> &Utf8Path {
        &self.run.workspace
    }

    /// Reads the rest of the run and joins it into the usual saved report.
    ///
    /// # Errors
    /// Returns the artifact and cause if the catalog, line map, build record or Lune output is
    /// unreadable or inconsistent.
    pub fn report(self, settings: ReportSettings) -> Result<RunReport, LuauRunRefusal> {
        let Self { directory, id, run } = self;
        read_run_report(&directory, id, run, settings)
    }
}

fn read_run_report(
    directory: &Utf8Path,
    id: String,
    run: LuauRun,
    settings: ReportSettings,
) -> Result<RunReport, LuauRunRefusal> {
    let catalog_path = directory.join(CATALOG_FILE);
    let catalog: LuauCatalog = decode_artifact(&catalog_path, &read_artifact(&catalog_path)?)?;
    catalog
        .check(&run.sources, &run.selection)
        .map_err(|source| LuauRunRefusal::Catalog {
            path: catalog_path,
            source: Box::new(source),
        })?;
    let line_map: LineMapFile =
        read_versioned(&directory.join(LINE_MAP_FILE), |file: &LineMapFile| {
            file.schema_version
        })?;
    let stages: StagesFile = read_versioned(&directory.join(STAGES_FILE), |file: &StagesFile| {
        file.schema_version
    })?;
    let stream_path = directory.join(STREAM_FILE);
    let mut join = LuauReportJoin {
        workspace: &run.workspace,
        sources: &run.sources,
        selection: &run.selection,
        skipped: run.skipped_scenarios,
        events: LuauEvents::read(&stream_path, &run.marker)?,
        line_map: LineMap::new(line_map),
        path: &stream_path,
    };
    let features = catalog
        .features
        .into_iter()
        .map(|feature| join.feature(feature))
        .collect::<Result<_, _>>()?;
    join.finish()?;
    let run_output = std::mem::take(&mut join.events.run_output);
    let stderr = read_artifact(&directory.join(STDERR_FILE))?;
    Ok(RunReport {
        run: RunFacts {
            id,
            started_at: run.started_at,
            finished_at: run.finished_at,
            runner: TestRunner::Lune,
            arguments: run.arguments,
            identity: RunIdentity::Recorded {
                workspace: run.workspace.into_string(),
                scope: RunScope::Luau(Box::new(LuauRunScope {
                    sources: run.sources,
                    selection: run.selection,
                    skipped_scenarios: run.skipped_scenarios,
                    retries: run.retries,
                    rojo_project: run.rojo_project,
                    out: run.out,
                    renderer: run.renderer,
                    case_timeout_seconds: run.case_timeout_seconds,
                    build: stages.build(),
                    output: LuauRunOutput {
                        run: run_output,
                        stderr: String::from_utf8_lossy(&stderr).into_owned(),
                    },
                })),
                manifest: ManifestReplay::NotRecorded,
            },
            discovery: DiscoveryEvidence::NotRecorded,
            source: run.source.provenance(),
            binaries: run.place.digests(),
            exit: run.exit,
        },
        settings,
        matcher_catalog: kit_matcher_catalog(catalog.matchers),
        features,
        unmatched_attempts: Vec::new(),
        read_issues: Vec::new(),
    })
}

fn read_artifact(path: &Utf8Path) -> Result<Vec<u8>, LuauRunRefusal> {
    fs::read(path).map_err(|source| LuauRunRefusal::Read {
        path: path.to_owned(),
        source,
    })
}

fn decode_artifact<Value: serde::de::DeserializeOwned>(
    path: &Utf8Path,
    bytes: &[u8],
) -> Result<Value, LuauRunRefusal> {
    serde_json::from_slice(bytes).map_err(|source| LuauRunRefusal::Decode {
        path: path.to_owned(),
        source,
    })
}

/// Reads an artifact that names its schema version, refusing any version but the one this reader
/// knows.
fn read_versioned<Value: serde::de::DeserializeOwned>(
    path: &Utf8Path,
    version: impl FnOnce(&Value) -> u64,
) -> Result<Value, LuauRunRefusal> {
    let value: Value = decode_artifact(path, &read_artifact(path)?)?;
    match version(&value) {
        SCHEMA_VERSION => Ok(value),
        version => Err(LuauRunRefusal::Version {
            path: path.to_owned(),
            version,
        }),
    }
}
