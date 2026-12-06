//! Why a run stopped before writing its report, with what each step saw.

use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};
use std::string::FromUtf8Error;

use camino::Utf8PathBuf;
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_report::{
    GoRunRefusal, HtmlReportRefusal, LuauRunRefusal, NativeTest, ReportReadRefusal,
    ReportWriteRefusal, RerunTargetRefusal, RunReportRefusal, RunnerExit, ScenarioFilterRefusal,
    ScenarioFilters, TestSelectionRefusal,
};
use nextest_metadata::RustBinaryId;
use thiserror::Error;

use crate::rerun_invocation::CargoTargetRefusal;

/// A step of the run that failed, holding the command line, exit status and output it saw.
#[derive(Debug, Error)]
pub(crate) enum RunRefusal {
    #[error(transparent)]
    ReadGoRun(#[from] Box<GoRunRefusal>),
    #[error("Go reports use `gwt test -case` to rerun a case")]
    GoRerun,
    #[error(transparent)]
    ReadLuauRun(#[from] Box<LuauRunRefusal>),
    #[error("roblox-ts reports use `oja-gwt test --case` to rerun a case")]
    LuauRerun,
    #[error("Gleam scenarios run through `cargo given-when-then gleam`")]
    GleamCargoRunner,
    #[error("Gleam scenario run was refused: {0}")]
    Gleam(#[from] crate::gleam_run::GleamRunRefusal),
    #[error(transparent)]
    Odin(#[from] crate::odin_run::OdinRunRefusal),
    #[error("Odin scenarios run through `cargo given-when-then odin`")]
    OdinCargoRunner,
    #[error("Cannot read the workspace metadata: {0}")]
    Metadata(#[source] cargo_metadata::Error),
    #[error("Cannot read the launch directory: {0}")]
    LaunchDirectory(#[source] io::Error),
    #[error("Cannot resolve {path} for workspace manifest evidence: {source}")]
    WorkspaceManifestPath {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot determine if Cargo config {path} is a file path: {source}")]
    CargoConfigPath {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot read the settings file {path}: {source}")]
    ReadSettings {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("The settings file {path} is refused: {source}")]
    Settings {
        path: Utf8PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("Use one settings file. Found both {root} and {config}")]
    MultipleSettingsFiles {
        root: Utf8PathBuf,
        config: Utf8PathBuf,
    },
    #[error("Cannot create the directory {directory}: {source}")]
    CreateDirectory {
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot start catalog collection at test binary {binary}: {source}")]
    StartCatalogWorker {
        binary: RustBinaryId,
        #[source]
        source: io::Error,
    },
    #[error("Cannot encode the nextest tool config {path}: {source}")]
    EncodeToolConfig {
        path: Utf8PathBuf,
        #[source]
        source: toml::ser::Error,
    },
    #[error("Cannot write the nextest tool config {path}: {source}")]
    WriteToolConfig {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("The run directory {path:?} has no UTF-8 file name to use as the run id")]
    RunDirectoryName { path: PathBuf },
    #[error(transparent)]
    Command(#[from] CommandRefusal),
    #[error(
        "{0}\nThis command passes its arguments to `cargo nextest list` as well as `cargo nextest run`, so options only `run` accepts go in a nextest profile in `.config/nextest.toml` or a `NEXTEST_*` environment variable."
    )]
    NextestListUsage(#[source] CommandFailure),
    #[error("Cannot read the build messages of {command}: {source}")]
    BuildMessages {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error(
        "{command} built a test binary of package {package_id}, which the workspace metadata does not list"
    )]
    UnknownPackage { command: String, package_id: String },
    #[error("Cannot read the Cargo test arguments {arguments:?}: {source}")]
    CargoTestArguments {
        arguments: Vec<String>,
        #[source]
        source: clap::Error,
    },
    #[error("Cannot read the saved nextest arguments {arguments:?}: {source}")]
    SavedNextestArguments {
        arguments: Vec<String>,
        #[source]
        source: clap::Error,
    },
    #[error("Cannot read the manifest selection in nextest arguments {arguments:?}: {source}")]
    NextestManifestArguments {
        arguments: Vec<String>,
        #[source]
        source: clap::Error,
    },
    #[error("Cannot read native test arguments {arguments:?}: {source}")]
    LibtestArguments {
        arguments: Vec<String>,
        #[source]
        source: getopts::Fail,
    },
    #[error(transparent)]
    ScenarioFilterInput(#[from] ScenarioFilterRefusal),
    #[error("{source}. Original runner arguments: {arguments:?}")]
    ScenarioFilterSelection {
        arguments: Vec<String>,
        #[source]
        source: ScenarioFilterRefusal,
    },
    #[error("Cannot replace nextest's selection in {arguments:?}: {source}")]
    NextestScenarioArguments {
        arguments: Vec<String>,
        #[source]
        source: clap::Error,
    },
    #[error("Cannot run the selected scenarios with Cargo's --no-run option in {arguments:?}")]
    ScenarioFilterNoRun { arguments: Vec<String> },
    #[error(
        "The runner selected different tests for {filters}. Missing {missing:?}. Unexpected {unexpected:?}. Runner arguments: {arguments:?}"
    )]
    ScenarioFilterMismatch {
        filters: Box<ScenarioFilters>,
        missing: Vec<NativeTest>,
        unexpected: Vec<NativeTest>,
        arguments: Vec<String>,
    },
    #[error(transparent)]
    ReadSavedReport(#[from] ReportReadRefusal),
    #[error(transparent)]
    RerunTarget(#[from] RerunTargetRefusal),
    #[error("Cannot rerun {case} ({native_test}): {source}")]
    RerunTargetKind {
        case: ScenarioCase<String>,
        native_test: String,
        #[source]
        source: CargoTargetRefusal,
    },
    #[error(transparent)]
    ScenarioCargoTarget(#[from] CargoTargetRefusal),
    #[error(
        "Cannot scope Cargo to {binary} with original arguments {arguments:?}. {source}\nUse `cargo given-when-then nextest` to filter scenarios within the original package selection."
    )]
    ScenarioCargoScope {
        binary: RustBinaryId,
        arguments: Vec<String>,
        #[source]
        source: Box<RunRefusal>,
    },
    #[error(
        "Scoping Cargo to {binary} selected {scoped} instead of its discovered binary {original}"
    )]
    ScenarioCargoBinaryChanged {
        binary: RustBinaryId,
        original: Utf8PathBuf,
        scoped: Utf8PathBuf,
    },
    #[error(
        "Rerun {case} requires only {native_test} in {binary}. The runner selected {selected:?}"
    )]
    RerunSelection {
        case: ScenarioCase<String>,
        binary: RustBinaryId,
        native_test: String,
        selected: Vec<NativeTest>,
    },
    #[error("{command} built a test binary of target {target}, which has no target kind")]
    TargetKind { command: String, target: String },
    #[error("The package manifest {manifest_path} has no parent directory to run its tests in")]
    ManifestDirectory { manifest_path: Utf8PathBuf },
    #[error("Cannot read the test list of {command}: {source}")]
    TestList {
        command: String,
        #[source]
        source: TestSelectionRefusal,
    },
    #[error(transparent)]
    Join(#[from] RunReportRefusal),
    #[error("Cannot write {path}: {source}")]
    ReportFile {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot write {path}: {source}")]
    WriteJson {
        path: Utf8PathBuf,
        #[source]
        source: ReportWriteRefusal,
    },
    #[error("Cannot write {path}: {source}")]
    WriteHtml {
        path: Utf8PathBuf,
        #[source]
        source: HtmlReportRefusal,
    },
}

/// A command's non-zero exit, with all the output it produced.
#[derive(Debug, Error)]
#[error("{command} exited with {status}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}")]
pub(crate) struct CommandFailure {
    pub(crate) command: String,
    pub(crate) status: ExitStatus,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// Why a command could not run or its standard output could not be read.
#[derive(Debug, Error)]
pub(crate) enum CommandRefusal {
    #[error("Cannot start {command}: {source}")]
    Spawn {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    CommandFailed(#[from] CommandFailure),
    #[error("{command} printed output that is not UTF-8: {source}")]
    OutputNotUtf8 {
        command: String,
        #[source]
        source: FromUtf8Error,
    },
}

/// The command as it would be typed, with the environment it sets.
pub(crate) fn command_line(command: &Command) -> String {
    format!("{command:?}")
}

/// Converts a subprocess exit into its saved report evidence.
pub(crate) fn runner_exit(status: ExitStatus) -> RunnerExit {
    match status.code() {
        Some(code) => RunnerExit::Code { code },
        None => RunnerExit::Signal {
            status: status.to_string(),
        },
    }
}

/// Runs a command to completion and returns its standard output, refusing a
/// non-zero exit with the standard error it printed.
pub(crate) fn captured_output(command: &mut Command) -> Result<String, CommandRefusal> {
    let output = command.output().map_err(|source| CommandRefusal::Spawn {
        command: command_line(command),
        source,
    })?;
    if !output.status.success() {
        return Err(CommandFailure {
            command: command_line(command),
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
        .into());
    }
    String::from_utf8(output.stdout).map_err(|source| CommandRefusal::OutputNotUtf8 {
        command: command_line(command),
        source,
    })
}
