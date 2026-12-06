//! What one `cargo given-when-then` run did: when, with which runner and arguments,
//! from which source revision and binaries, and how the runner exited.

use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

use camino::Utf8PathBuf;
use given_when_then::scenario_catalog::ScenarioRun;
use given_when_then::scenario_run::NativeAssertion;
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_names::Tag;
use jiff::Timestamp;
use nextest_metadata::RustBinaryId;
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use super::code_frame::FramedPosition;
use super::luau_run_scope::{CaseRetries, LuauBuild, LuauSources, SkippedScenarios};
use super::rerun_command::RerunTarget;
use super::run_provenance::{BinaryDigest, ObservedIoError, SourceProvenance};
use super::scenario_filters::ScenarioFilters;

/// The facts of one run that every case of its report shares.
#[derive(Debug, Deserialize, Serialize)]
pub struct RunFacts {
    /// The name of the run's directory.
    pub id: String,
    pub started_at: Timestamp,
    pub finished_at: Timestamp,
    pub runner: TestRunner,
    /// The arguments passed through to the runner, or the original arguments when Cargo
    /// ran target-specific commands recorded in the run scope.
    pub arguments: Vec<String>,
    #[serde(default, skip_serializing_if = "RunIdentity::is_not_recorded")]
    pub identity: RunIdentity,
    #[serde(default, skip_serializing_if = "DiscoveryEvidence::is_not_recorded")]
    pub discovery: DiscoveryEvidence,
    pub source: SourceProvenance,
    pub binaries: Vec<BinaryDigest>,
    pub exit: RunnerExit,
}

impl RunFacts {
    /// The recorded path context for replaying the native manifest option.
    #[must_use]
    pub fn manifest_replay(&self) -> &ManifestReplay {
        match &self.identity {
            RunIdentity::Recorded { manifest, .. } => manifest,
            RunIdentity::NotRecorded => &ManifestReplay::NotRecorded,
        }
    }

    /// The saved arguments for the target containing a case, or the run's original arguments.
    #[must_use]
    pub fn rerun_arguments(&self, binary: &RustBinaryId) -> &[String] {
        match &self.identity {
            RunIdentity::Recorded {
                scope:
                    RunScope::Filtered {
                        cargo_targets: Some(executions),
                        ..
                    },
                ..
            } => executions
                .targets
                .iter()
                .find(|target| target.binary == *binary)
                .map_or(self.arguments.as_slice(), |target| &target.arguments),
            RunIdentity::Recorded {
                scope:
                    RunScope::Original
                    | RunScope::Filtered {
                        cargo_targets: None,
                        ..
                    }
                    | RunScope::Rerun { .. }
                    | RunScope::Go(_)
                    | RunScope::GoInvocations(_)
                    | RunScope::Luau(_),
                ..
            }
            | RunIdentity::NotRecorded => &self.arguments,
        }
    }
}

/// The workspace and selection recorded when the runner started.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunIdentity {
    /// The runner recorded the workspace and scope.
    Recorded {
        workspace: String,
        scope: RunScope,
        #[serde(default, skip_serializing_if = "ManifestReplay::is_not_recorded")]
        manifest: ManifestReplay,
    },
    /// The saved report did not record the workspace or scope.
    #[default]
    NotRecorded,
}

/// The launch directory and recorded paths for an explicit manifest and its build options.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ManifestReplay {
    /// The run used an implicit manifest or the report predates manifest evidence.
    #[default]
    NotRecorded,
    Explicit(Box<ExplicitManifestReplay>),
}

/// Path evidence recorded when the runner received an explicit manifest.
#[derive(Debug, Deserialize, Serialize)]
pub struct ExplicitManifestReplay {
    pub launch_directory: Utf8PathBuf,
    pub workspace_root: Utf8PathBuf,
    pub manifest_path: BuildPathReplay,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_files: Vec<ConfigFileReplay>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_directories: Vec<BuildPathReplay>,
}

/// Which recorded `--config` occurrence was a file and how to replay its path.
#[derive(Debug, Deserialize, Serialize)]
pub struct ConfigFileReplay {
    pub index: usize,
    pub path: BuildPathReplay,
}

/// The recorded spelling of a file or directory used to build the tests.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BuildPathReplay {
    /// The path was established relative to the selected workspace.
    WorkspaceRelative { path: Utf8PathBuf },
    /// The original absolute spelling was preserved without resolving its components.
    LaunchAnchored { path: Utf8PathBuf },
}

impl BuildPathReplay {
    /// The path argument for a rerun launched from a workspace root.
    #[must_use]
    pub fn argument(&self) -> &str {
        match self {
            Self::WorkspaceRelative { path } | Self::LaunchAnchored { path } => path.as_str(),
        }
    }
}

impl ManifestReplay {
    fn is_not_recorded(&self) -> bool {
        match self {
            Self::NotRecorded => true,
            Self::Explicit(_) => false,
        }
    }
}

impl RunIdentity {
    fn is_not_recorded(&self) -> bool {
        match self {
            Self::Recorded { .. } => false,
            Self::NotRecorded => true,
        }
    }
}

/// How the command selected the cases for this run.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunScope {
    Original,
    Filtered {
        filters: ScenarioFilters,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cargo_targets: Option<Box<CargoTargetExecutions>>,
    },
    Rerun {
        target: RerunTarget,
    },
    Go(Box<GoRunScope>),
    GoInvocations(Box<GoInvocationScope>),
    Luau(Box<LuauRunScope>),
}

/// The saved scope of one `oja-gwt test` run of a roblox-ts project in Lune.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LuauRunScope {
    pub sources: LuauSources,
    pub selection: LuauSelection,
    pub skipped_scenarios: SkippedScenarios,
    pub retries: CaseRetries,
    /// The Rojo project file, relative to the workspace, that built the place.
    pub rojo_project: String,
    /// The directory that holds each run's directory.
    pub out: String,
    pub renderer: RendererSelection,
    /// How long one case could run before the run interrupted it.
    pub case_timeout_seconds: NonZeroU32,
    pub build: LuauBuild,
    pub output: LuauRunOutput,
}

impl LuauRunScope {
    /// The `oja-gwt test` command that runs one case again with this run's project, renderer,
    /// case time limit and retry policy; a skipped scenario's case runs with `--include-skipped`.
    pub(super) fn rerun_words(
        &self,
        workspace: &str,
        key: &str,
        disposition: &ScenarioRun,
    ) -> Vec<String> {
        // `--project` names the project, so the command runs from any directory.
        let mut words: Vec<String> = [
            "oja-gwt",
            "test",
            "--project",
            workspace,
            "--case",
            key,
            "--rojo-project",
            self.rojo_project.as_str(),
            "--out",
            self.out.as_str(),
        ]
        .map(str::to_owned)
        .into();
        match &self.renderer {
            RendererSelection::OnPath => {}
            RendererSelection::Explicit { executable } => {
                words.extend(["--renderer".to_owned(), executable.clone()]);
            }
        }
        words.extend([
            "--case-timeout".to_owned(),
            self.case_timeout_seconds.to_string(),
        ]);
        match self.retries {
            CaseRetries::None => {}
            CaseRetries::Retry { retries, flaky } => words.extend([
                "--retries".to_owned(),
                retries.to_string(),
                "--flaky-result".to_owned(),
                flaky.to_string(),
            ]),
        }
        match disposition {
            ScenarioRun::Runs => {}
            ScenarioRun::Skipped { .. } => words.push("--include-skipped".to_owned()),
        }
        words
    }
}

/// The cases an `oja-gwt test` run selected: all of them, one case by its catalog identity, or the
/// scenarios that match every filter.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum LuauSelection {
    All,
    Single { behavior: String },
    Example { behavior: String, key: String },
    Filtered { filters: ScenarioFilters },
}

/// A declared case with the catalog fields a selection reads.
#[derive(Clone, Copy)]
pub(super) struct SelectableCase<'catalog> {
    pub(super) feature: &'catalog str,
    pub(super) tags: &'catalog [Tag],
    pub(super) case: ScenarioCase<&'catalog str>,
}

/// Why a selection leaves a case out.
#[derive(Clone, Copy)]
pub(super) enum LuauSelectionGap {
    OtherCase,
    Filtered,
}

impl LuauSelection {
    /// Whether the selection runs `selectable`, or why it leaves it out.
    pub(super) fn excludes(&self, selectable: SelectableCase<'_>) -> Option<LuauSelectionGap> {
        let SelectableCase {
            feature,
            tags,
            case,
        } = selectable;
        let named = match (self, case) {
            (Self::All, _) => true,
            (
                Self::Filtered { filters },
                ScenarioCase::Single { behavior } | ScenarioCase::Example { behavior, .. },
            ) => {
                return (!filters.matches(feature, behavior, tags))
                    .then_some(LuauSelectionGap::Filtered);
            }
            (Self::Single { behavior: selected }, ScenarioCase::Single { behavior }) => {
                behavior == selected
            }
            (
                Self::Example {
                    behavior: selected_behavior,
                    key: selected_key,
                },
                ScenarioCase::Example { behavior, key },
            ) => behavior == selected_behavior && key == selected_key,
            (Self::Single { .. }, ScenarioCase::Example { .. })
            | (Self::Example { .. }, ScenarioCase::Single { .. }) => false,
        };
        (!named).then_some(LuauSelectionGap::OtherCase)
    }

    /// The one case the selection names, for a selection of one case.
    pub(super) fn single_case(&self) -> Option<ScenarioCase<&str>> {
        match self {
            Self::All | Self::Filtered { .. } => None,
            Self::Single { behavior } => Some(ScenarioCase::Single {
                behavior: behavior.as_str(),
            }),
            Self::Example { behavior, key } => Some(ScenarioCase::Example {
                behavior: behavior.as_str(),
                key: key.as_str(),
            }),
        }
    }
}

/// What the Lune run printed outside every case, and its standard error.
#[derive(Debug, Deserialize, Serialize)]
pub struct LuauRunOutput {
    pub run: String,
    pub stderr: String,
}

/// The Cargo commands used when test names alone could not identify the selected cases.
#[derive(Debug, Deserialize, Serialize)]
pub struct CargoTargetExecutions {
    pub targets: Vec<CargoTargetExecution>,
}

/// The command arguments and outcome for one Cargo target.
#[derive(Debug, Deserialize, Serialize)]
pub struct CargoTargetExecution {
    pub binary: RustBinaryId,
    pub arguments: Vec<String>,
    pub outcome: CargoTargetOutcome,
}

/// Whether Cargo returned an exit status or its process could not be started.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CargoTargetOutcome {
    Exited { exit: RunnerExit },
    CouldNotStart { source: ObservedIoError },
}

/// The saved scope of one native Go test command.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoRunScope {
    pub selection: GoSelection,
    #[serde(flatten)]
    pub context: GoRunContext,
}

/// The workspace-relative command inputs and shared output of a Go test run.
#[derive(Debug, Deserialize, Serialize)]
pub struct GoRunContext {
    pub packages: Vec<String>,
    pub tags: String,
    pub renderer: RendererSelection,
    #[serde(default, skip_serializing_if = "is_default")]
    pub skip_policy: GoSkipPolicy,
    pub output: GoRunOutput,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retry_invocations: Vec<GoRetryInvocation>,
}

/// The process result and output outside the case for one exact Go retry.
#[derive(Debug, Deserialize, Serialize)]
pub struct GoRetryInvocation {
    pub case: ScenarioCase<String>,
    pub attempt: NonZeroUsize,
    pub outcome: GoInvocationOutcome,
    pub output: GoRunOutput,
}

const GO_INCLUDE_AUTHORED_ENV: &str = "GWT_INCLUDE_SKIPPED=1";

/// Whether a Go run opted in to executing scenarios marked skipped by their authors.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum GoSkipPolicy {
    #[default]
    #[serde(skip)]
    RespectAuthored,
    IncludeAuthored,
}

fn is_default<Value: Default + PartialEq>(value: &Value) -> bool {
    value == &Value::default()
}

impl GoSkipPolicy {
    pub(super) const fn environment(self) -> Option<&'static str> {
        match self {
            Self::RespectAuthored => None,
            Self::IncludeAuthored => Some(GO_INCLUDE_AUTHORED_ENV),
        }
    }
}

/// One recorded Go invocation per selected package.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoInvocationScope {
    pub selection: GoInvocationSelection,
    pub invocations: Vec<GoInvocation>,
    pub context: GoRunContext,
}

/// The declared criteria and exact case addresses for Go package invocations.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum GoInvocationSelection {
    Single {
        behavior: String,
    },
    Case {
        behavior: String,
        key: String,
    },
    Filters {
        filters: ScenarioFilters,
        cases: Vec<GoSelectedCase>,
    },
}

impl GoInvocationSelection {
    pub(super) fn exact_case(&self) -> Option<ScenarioCase<&str>> {
        match self {
            Self::Single { behavior } => Some(ScenarioCase::Single { behavior }),
            Self::Case { behavior, key } => Some(ScenarioCase::Example { behavior, key }),
            Self::Filters { .. } => None,
        }
    }
}

pub(super) fn go_run_context(identity: &RunIdentity) -> Option<(&str, &GoRunContext)> {
    match identity {
        RunIdentity::Recorded {
            workspace,
            scope: RunScope::Go(scope),
            ..
        } => Some((workspace, &scope.context)),
        RunIdentity::Recorded {
            workspace,
            scope: RunScope::GoInvocations(scope),
            ..
        } => Some((workspace, &scope.context)),
        RunIdentity::Recorded {
            scope:
                RunScope::Original
                | RunScope::Filtered { .. }
                | RunScope::Rerun { .. }
                | RunScope::Luau(_),
            ..
        }
        | RunIdentity::NotRecorded => None,
    }
}

/// The identity of one selected case in the Go catalog.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(try_from = "GoCaseWire", into = "GoCaseWire")]
pub struct GoSelectedCase(ScenarioCase<String>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GoCaseWire {
    #[serde(
        default,
        deserialize_with = "read_present",
        skip_serializing_if = "Option::is_none"
    )]
    kind: Option<GoCaseKind>,
    behavior: String,
    #[serde(
        default,
        deserialize_with = "read_present",
        skip_serializing_if = "Option::is_none"
    )]
    key: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum GoCaseKind {
    Single,
}

pub(super) fn read_present<'input, Value, Decoder>(
    decoder: Decoder,
) -> Result<Option<Value>, Decoder::Error>
where
    Value: Deserialize<'input>,
    Decoder: Deserializer<'input>,
{
    Value::deserialize(decoder).map(Some)
}

#[derive(Debug, Error)]
enum GoCaseWireRefusal {
    #[error("Single Go case {behavior:?} cannot have an example key {key:?}")]
    KeyForSingle { behavior: String, key: String },
    #[error("Go case {behavior:?} needs an example key or kind \"single\"")]
    MissingCaseForm { behavior: String },
}

impl TryFrom<GoCaseWire> for GoSelectedCase {
    type Error = GoCaseWireRefusal;

    fn try_from(case: GoCaseWire) -> Result<Self, Self::Error> {
        let GoCaseWire {
            kind,
            behavior,
            key,
        } = case;
        match (kind, key) {
            (Some(GoCaseKind::Single), None) => Ok(Self(ScenarioCase::Single { behavior })),
            (None, Some(key)) => Ok(Self(ScenarioCase::Example { behavior, key })),
            (Some(GoCaseKind::Single), Some(key)) => {
                Err(GoCaseWireRefusal::KeyForSingle { behavior, key })
            }
            (None, None) => Err(GoCaseWireRefusal::MissingCaseForm { behavior }),
        }
    }
}

impl From<GoSelectedCase> for GoCaseWire {
    fn from(case: GoSelectedCase) -> Self {
        match case.0 {
            ScenarioCase::Single { behavior } => Self {
                kind: Some(GoCaseKind::Single),
                behavior,
                key: None,
            },
            ScenarioCase::Example { behavior, key } => Self {
                kind: None,
                behavior,
                key: Some(key),
            },
        }
    }
}

impl GoSelectedCase {
    /// The single scenario or example recorded in the Go catalog.
    pub(super) fn case(&self) -> ScenarioCase<&str> {
        match &self.0 {
            ScenarioCase::Single { behavior } => ScenarioCase::Single { behavior },
            ScenarioCase::Example { behavior, key } => ScenarioCase::Example { behavior, key },
        }
    }
}

/// One package's original arguments and the result of trying to run them.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoInvocation {
    pub package: String,
    pub arguments: Vec<String>,
    pub outcome: GoInvocationOutcome,
}

/// The exit status or launch refusal for one selected package.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum GoInvocationOutcome {
    Exited { exit: RunnerExit },
    CouldNotStart { reason: String },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum GoSelection {
    All,
    Case { behavior: String, key: String },
}

/// How `gwt test` or `oja-gwt test` chose the executable that rendered the run.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RendererSelection {
    OnPath,
    Explicit { executable: String },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GoRunOutput {
    pub build: String,
    pub test: String,
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_assertions: Vec<GoTestAssertions>,
}

/// Assertions recorded by a native Go test outside a catalog case.
#[derive(Debug, Deserialize, Serialize)]
pub struct GoTestAssertions {
    pub package: String,
    pub test: String,
    pub assertions: Vec<NativeAssertion<FramedPosition>>,
}

/// Discovery measurements from this run, or their absence from an older report.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(untagged)]
pub enum DiscoveryEvidence {
    Recorded(DiscoveryTiming),
    Odin(OdinTiming),
    #[default]
    NotRecorded,
}

impl DiscoveryEvidence {
    fn is_not_recorded(&self) -> bool {
        match self {
            Self::Recorded(_) | Self::Odin(_) => false,
            Self::NotRecorded => true,
        }
    }
}

/// Elapsed time in each phase of an Odin run.
#[derive(Debug, Deserialize, Serialize)]
pub struct OdinTiming {
    pub built_binaries: usize,
    pub collected_catalogs: usize,
    pub build_elapsed: Duration,
    pub catalog_elapsed: Duration,
    pub test_elapsed: Duration,
}

/// How long the runner spent listing test binaries and collecting their catalogs.
#[derive(Debug, Deserialize, Serialize)]
pub struct DiscoveryTiming {
    /// The number of distinct test executables listed by the runner.
    pub listed_binaries: usize,
    pub listing_elapsed: Duration,
    /// The number of saved catalog fragments read from those executables.
    pub collected_catalogs: usize,
    pub catalog_elapsed: Duration,
}

/// The test runner that ran the cases.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestRunner {
    CargoTest,
    Nextest,
    Go,
    /// `oja-gwt test` ran a roblox-ts project's scenarios in Lune.
    Lune,
    /// `gleam test` ran a project's scenarios on Erlang.
    Gleam,
    /// Odin ran the procedures in the compiled test binary.
    Odin,
}

impl TestRunner {
    /// The command that runs the tests, before the arguments passed through to it.
    #[must_use]
    pub fn command(self) -> &'static [&'static str] {
        match self {
            Self::CargoTest => &["cargo", "test"],
            Self::Nextest => &["cargo", "nextest", "run"],
            Self::Go => &["go", "test"],
            Self::Lune => &["oja-gwt", "test"],
            Self::Gleam => &["cargo", "given-when-then", "gleam"],
            Self::Odin => &["cargo", "given-when-then", "odin"],
        }
    }
}

/// A native process exit, or the overall exit of a run with several native processes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunnerExit {
    Code { code: i32 },
    Signal { status: String },
}
