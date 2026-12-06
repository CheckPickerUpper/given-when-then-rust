//! What an `oja-gwt test` run recorded about the options it ran with and how it built the place:
//! the scenario modules it loaded, whether authored skips ran, its retry policy and the time each
//! build step took.

use std::num::NonZeroU32;
use std::time::Duration;

use camino::Utf8PathBuf;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::run_facts::RunnerExit;

/// The scenario modules a run loaded: every module in the project, or the ones its path
/// arguments matched.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LuauSources {
    All,
    Modules {
        /// The paths and globs given to `oja-gwt test`, as typed.
        patterns: Vec<String>,
        /// The project-relative scenario modules they matched.
        modules: Vec<String>,
    },
}

impl LuauSources {
    /// Whether the run loaded the scenario module at this project-relative path.
    pub(super) fn includes(&self, module: &str) -> bool {
        match self {
            Self::All => true,
            Self::Modules { modules, .. } => modules.iter().any(|loaded| loaded == module),
        }
    }
}

/// Whether a run kept the author's skips, or ran skipped scenarios with `--include-skipped`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkippedScenarios {
    Skip,
    Run,
}

/// How many times a run ran a failed case again, and what a case that then passed counts as.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaseRetries {
    None,
    Retry {
        retries: NonZeroU32,
        flaky: FlakyResult,
    },
}

/// What a case that failed and then passed on a retry counts as.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum FlakyResult {
    Pass,
    Fail,
}

/// How long the run took to read its catalog, and each step that built what the cases ran in.
#[derive(Debug, Deserialize, Serialize)]
pub struct LuauBuild {
    pub catalog: CatalogRead,
    pub stages: Vec<BuildStage>,
}

/// The catalog read from the project's TypeScript source.
#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogRead {
    pub elapsed: Duration,
    /// How many scenario modules the catalog was read from.
    pub modules: usize,
}

/// One build step: rbxtsc, `rojo build`, `rojo sourcemap`, or the project's own build command.
#[derive(Debug, Deserialize, Serialize)]
pub struct BuildStage {
    pub name: BuildStageName,
    pub command: Vec<String>,
    pub directory: Utf8PathBuf,
    pub started_at: Timestamp,
    pub elapsed: Duration,
    pub outcome: BuildStageOutcome,
    /// The files in the run directory that keep the step's standard output and standard error.
    pub stdout: Utf8PathBuf,
    pub stderr: Utf8PathBuf,
}

/// Which build step ran.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
pub enum BuildStageName {
    /// rbxtsc, or the project's own build command.
    #[strum(serialize = "Compile")]
    Compile,
    #[strum(serialize = "Place build")]
    Place,
    #[strum(serialize = "Rojo sourcemap")]
    Sourcemap,
}

/// How a build step ended.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BuildStageOutcome {
    Succeeded,
    Failed { exit: RunnerExit },
    NotStarted { reason: String },
}
