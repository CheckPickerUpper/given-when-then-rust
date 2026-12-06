//! Read `luau-run.json` and `stages.json`, the facts `oja-gwt test` saved about the run itself:
//! its options, the checkout and place readings taken before and after the cases ran, and how
//! long each build step took.

use std::num::NonZeroU32;
use std::time::Duration;

use camino::Utf8PathBuf;
use jiff::Timestamp;
use serde::Deserialize;

use crate::luau_run_scope::{
    BuildStage, BuildStageName, BuildStageOutcome, CaseRetries, CatalogRead, LuauBuild,
    LuauSources, SkippedScenarios,
};
use crate::run_facts::{LuauSelection, RendererSelection, RunnerExit};
use crate::run_provenance::{
    BinaryDigest, BinaryReadFailure, GitReadFailure, ObservedIoError, RunObservation,
    SourceProvenance, WorktreeStatus, compare_run_readings,
};

/// The run facts `oja-gwt test` saved beside the catalog and Lune's output.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauRun {
    pub(super) schema_version: u64,
    pub(super) workspace: Utf8PathBuf,
    pub(super) started_at: Timestamp,
    pub(super) finished_at: Timestamp,
    pub(super) marker: String,
    pub(super) sources: LuauSources,
    pub(super) selection: LuauSelection,
    pub(super) arguments: Vec<String>,
    pub(super) rojo_project: String,
    pub(super) out: String,
    pub(super) renderer: RendererSelection,
    pub(super) case_timeout_seconds: NonZeroU32,
    pub(super) skipped_scenarios: SkippedScenarios,
    pub(super) retries: CaseRetries,
    pub(super) exit: RunnerExit,
    pub(super) source: KitSource,
    pub(super) place: KitPlace,
}

/// One reading of an input to the run, or why it could not be taken.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum KitReading<Value, Failure> {
    Read { value: Value },
    Unreadable { failure: Failure },
}

impl<Value, Failure> KitReading<Value, Failure> {
    fn into_result<Reported>(
        self,
        report: impl FnOnce(Failure) -> Reported,
    ) -> Result<Value, Reported> {
        match self {
            Self::Read { value } => Ok(value),
            Self::Unreadable { failure } => Err(report(failure)),
        }
    }
}

/// The reading taken before the cases ran and the one taken after.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KitReadingPair<Value, Failure> {
    start: KitReading<Value, Failure>,
    end: KitReading<Value, Failure>,
}

impl<Value: PartialEq, Failure> KitReadingPair<Value, Failure> {
    fn observation<Reported>(
        self,
        report: impl Fn(Failure) -> Reported,
    ) -> RunObservation<Value, Reported> {
        compare_run_readings(
            self.start.into_result(&report),
            self.end.into_result(&report),
        )
    }
}

/// The checkout's commit and Git status around the run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KitSource {
    commit: KitReadingPair<String, KitGitFailure>,
    worktree: KitReadingPair<WorktreeStatus, KitGitFailure>,
}

/// Why a Git command could not establish a checkout fact.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum KitGitFailure {
    Spawn {
        command: String,
        source: ObservedIoError,
    },
    Exit {
        command: String,
        exit: RunnerExit,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// Git printed bytes that are not UTF-8; the report finds where from the bytes themselves.
    NotUtf8 { command: String, stdout: Vec<u8> },
}

impl From<KitGitFailure> for GitReadFailure {
    fn from(failure: KitGitFailure) -> Self {
        match failure {
            KitGitFailure::Spawn { command, source } => Self::Spawn { command, source },
            KitGitFailure::Exit {
                command,
                exit,
                stdout,
                stderr,
            } => Self::Exit {
                command,
                exit,
                stdout,
                stderr,
            },
            KitGitFailure::NotUtf8 { command, stdout } => {
                let (valid_up_to, invalid_byte_count) = match std::str::from_utf8(&stdout) {
                    Ok(text) => (text.len(), None),
                    Err(error) => (error.valid_up_to(), error.error_len()),
                };
                Self::NotUtf8 {
                    command,
                    stdout,
                    valid_up_to,
                    invalid_byte_count,
                }
            }
        }
    }
}

impl KitSource {
    pub(super) fn provenance(self) -> SourceProvenance {
        SourceProvenance {
            commit: self.commit.observation(GitReadFailure::from),
            worktree: self.worktree.observation(GitReadFailure::from),
        }
    }
}

/// The place the cases ran in: one `oja-gwt test` built and hashed around the run, or one the
/// project's own host built, which the run never saw.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum KitPlace {
    Built {
        path: Utf8PathBuf,
        sha256: KitReadingPair<String, KitFileFailure>,
    },
    HostBuilt,
}

/// Why the built place could not be hashed.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum KitFileFailure {
    Open { source: ObservedIoError },
    Read { source: ObservedIoError },
}

/// The name the report gives the built place among the run's hashed files.
const PLACE_DIGEST_ID: &str = "place";

impl KitPlace {
    /// The built place's digests, or none for a place the project's host built.
    pub(super) fn digests(self) -> Vec<BinaryDigest> {
        match self {
            Self::HostBuilt => Vec::new(),
            Self::Built { path, sha256 } => vec![BinaryDigest {
                id: PLACE_DIGEST_ID.to_owned(),
                path,
                sha256: sha256.observation(|failure| match failure {
                    KitFileFailure::Open { source } => BinaryReadFailure::Open { source },
                    KitFileFailure::Read { source } => BinaryReadFailure::Read { source },
                }),
            }],
        }
    }
}

/// `stages.json`: the catalog read and each build step.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StagesFile {
    pub(super) schema_version: u64,
    catalog: KitCatalogTiming,
    stages: Vec<KitStage>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KitCatalogTiming {
    elapsed_ms: u64,
    modules: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KitStage {
    name: BuildStageName,
    command: Vec<String>,
    directory: Utf8PathBuf,
    started_at: Timestamp,
    elapsed_ms: u64,
    outcome: BuildStageOutcome,
    stdout: Utf8PathBuf,
    stderr: Utf8PathBuf,
}

impl StagesFile {
    /// The build record; each step's output files stay named relative to the run directory.
    pub(super) fn build(self) -> LuauBuild {
        LuauBuild {
            catalog: CatalogRead {
                elapsed: Duration::from_millis(self.catalog.elapsed_ms),
                modules: self.catalog.modules,
            },
            stages: self
                .stages
                .into_iter()
                .map(|stage| BuildStage {
                    name: stage.name,
                    command: stage.command,
                    directory: stage.directory,
                    started_at: stage.started_at,
                    elapsed: Duration::from_millis(stage.elapsed_ms),
                    outcome: stage.outcome,
                    stdout: stage.stdout,
                    stderr: stage.stderr,
                })
                .collect(),
        }
    }
}
