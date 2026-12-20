use std::io;
use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use given_when_then_names::steps::{AdditionalStepLabel, StepPhase};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::report_tool::ResolvedSettings;

pub(crate) const RUN_INPUT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunInput {
    pub(crate) schema_version: u32,
    pub(crate) id: String,
    pub(crate) started_at: Timestamp,
    pub(crate) finished_at: Timestamp,
    pub(crate) workspace: Utf8PathBuf,
    pub(crate) runner: RunnerInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) settings: Option<ResolvedSettings>,
    pub(crate) exit: RunnerExit,
    pub(crate) provenance: RunProvenance,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) filters: Option<AppliedFilters>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) timings: Vec<RunTiming>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) details: Vec<RunDetail>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<RunOutputBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) empty_verdict: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) matchers: Vec<CatalogMatcher>,
    pub(crate) features: Vec<WireFeature>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunnerInfo {
    pub(crate) name: String,
    pub(crate) command: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) arguments: Vec<String>,
    pub(crate) unit_label: String,
    pub(crate) language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unexpected_pass_hint: Option<String>,
    pub(crate) metadata: Value,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AppliedFilters {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) behaviors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) features: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunTiming {
    pub(crate) label: String,
    pub(crate) duration_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunDetail {
    pub(crate) label: String,
    pub(crate) value: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunOutputBlock {
    pub(crate) label: String,
    pub(crate) text: String,
    pub(crate) ansi: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CatalogMatcher {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) explanation: String,
    pub(crate) example: String,
    pub(crate) source: WireMatcherSource,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireMatcherSource {
    BuiltIn,
    Declared {
        container: String,
        position: WireSourcePosition,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WireFeature {
    pub(crate) name: String,
    pub(crate) sections: Vec<WireFeatureSection>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireFeatureSection {
    Scenario {
        scenario: Box<InputScenario>,
    },
    Rule {
        name: String,
        scenarios: Vec<InputScenario>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct InputScenario {
    pub(crate) behavior: String,
    pub(crate) sentence: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) position: Option<WireSourcePosition>,
    pub(crate) body: InputScenarioBody,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum InputScenarioBody {
    ToDo,
    Cases {
        steps: WireScenarioSteps,
        cases: Vec<InputCase>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WireScenarioSteps {
    pub(crate) given: WirePhaseSteps,
    pub(crate) when: WirePhaseSteps,
    pub(crate) then: WirePhaseSteps,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WirePhaseSteps {
    pub(crate) primary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) additional: Vec<WireAdditionalStep>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WireAdditionalStep {
    pub(crate) label: AdditionalStepLabel,
    pub(crate) sentence: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct InputCase {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    pub(crate) native_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) values: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) steps: Option<WireScenarioSteps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rerun_command: Option<RerunCommandSpec>,
    pub(crate) outcome: CaseInputOutcome,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RerunCommandSpec {
    pub(crate) command: Vec<RerunCommandPart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) working_directory: Option<Utf8PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RerunCommandPart {
    Literal { value: String },
    ReportJsonPath,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CaseInputOutcome {
    NotRun {
        summary: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        authored_skip: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<WireScenarioProgress>,
    },
    Ran {
        attempts: Vec<CaseAttempt>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flaky_rejection: Option<FlakyRejection>,
    },
    Incomplete {
        summary: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        earlier_attempts: Vec<CaseAttempt>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<AttemptOutput>,
        #[serde(skip_serializing_if = "Option::is_none")]
        log_path: Option<Utf8PathBuf>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CaseAttempt {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) number: Option<NonZeroUsize>,
    pub(crate) duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) completed_at: Option<Timestamp>,
    pub(crate) output: AttemptOutput,
    pub(crate) result: AttemptResult,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptOutput {
    Captured { stdout: String, stderr: String },
    NotCaptured { reason: String },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptResult {
    Passed,
    NotYetProven {
        step: WireStepRef,
        assertion: AssertionFailure,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<String>,
    },
    UnexpectedPass {
        step: WireStepRef,
        assertion: AssertionFailure,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<String>,
    },
    Failed {
        failure: AttemptFailure,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptFailure {
    Assertions {
        step: WireStepRef,
        #[serde(skip_serializing_if = "Option::is_none")]
        declaration: Option<WireSourcePosition>,
        assertions: Vec<AssertionFailure>,
    },
    Panic {
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<WireStepRef>,
        message: String,
        location: WirePanicLocation,
    },
    UnknownStep {
        summary: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<WireScenarioProgress>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AssertionFailure {
    pub(crate) kind: AssertionFailureKind,
    pub(crate) matcher_id: String,
    pub(crate) matcher_label: String,
    pub(crate) polarity: WireAssertionPolarity,
    pub(crate) expected: String,
    pub(crate) received: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) position: Option<WireSourcePosition>,
    pub(crate) call_site: WireCallSite,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AssertionFailureKind {
    Mismatch,
    Refused {
        reason: String,
    },
    UnconfirmedMark {
        expected_to_fail: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WireAssertionPolarity {
    Affirmed,
    Negated,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireCallSite {
    InStep,
    Called {
        position: WireSourcePosition,
    },
    NotFound {
        reason: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        frames: Vec<WireSourcePosition>,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WirePanicLocation {
    At {
        position: WireSourcePosition,
        call_site: WireCallSite,
    },
    Missing {
        reason: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct WireSourcePosition {
    pub(crate) file: Utf8PathBuf,
    pub(crate) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) column: Option<usize>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireStepRef {
    Primary {
        phase: StepPhase,
    },
    Additional {
        phase: StepPhase,
        ordinal: usize,
        label: AdditionalStepLabel,
    },
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireScenarioProgress {
    BeforeStep,
    InStep { step: WireStepRef },
    AllStepsPassed,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct FlakyRejection {
    pub(crate) message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RunnerExit {
    Code { code: i32 },
    Signal { signal: i32 },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RunObservation<Value, ReadFailure> {
    Stable {
        value: Value,
    },
    Changed {
        start: Value,
        end: Value,
    },
    Indeterminate {
        reading: UnreadableRunObservation<Value, ReadFailure>,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum UnreadableRunObservation<Value, ReadFailure> {
    Start {
        start: ReadFailure,
        end: Value,
    },
    End {
        start: Value,
        end: ReadFailure,
    },
    Both {
        start: ReadFailure,
        end: ReadFailure,
    },
}

pub(crate) struct RunReadings<Value, ReadFailure> {
    pub(crate) start: Result<Value, ReadFailure>,
    pub(crate) end: Result<Value, ReadFailure>,
}

#[must_use]
pub(crate) fn compare_run_readings<Value: PartialEq, ReadFailure>(
    readings: RunReadings<Value, ReadFailure>,
) -> RunObservation<Value, ReadFailure> {
    let reading = match (readings.start, readings.end) {
        (Ok(start), Ok(end)) if start == end => return RunObservation::Stable { value: start },
        (Ok(start), Ok(end)) => return RunObservation::Changed { start, end },
        (Err(start), Ok(end)) => UnreadableRunObservation::Start { start, end },
        (Ok(start), Err(end)) => UnreadableRunObservation::End { start, end },
        (Err(start), Err(end)) => UnreadableRunObservation::Both { start, end },
    };
    RunObservation::Indeterminate { reading }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SourceProvenance {
    pub(crate) commit: RunObservation<String, GitReadFailure>,
    pub(crate) worktree: RunObservation<WorktreeStatus, GitReadFailure>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct WorktreeStatus {
    pub(crate) entries: Vec<String>,
}

#[derive(Clone, Debug, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum GitReadFailure {
    #[error("Cannot start {command}: {source}")]
    Spawn {
        command: String,
        #[source]
        source: ObservedIoError,
    },
    #[error("{command} exited with {exit:?}: {}", .stderr.escape_ascii())]
    Exit {
        command: String,
        exit: RunnerExit,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    #[error("{command} printed non-UTF-8 output at byte {valid_up_to}")]
    NotUtf8 {
        command: String,
        stdout: Vec<u8>,
        valid_up_to: usize,
        invalid_byte_count: Option<usize>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ArtifactDigest {
    pub(crate) id: String,
    pub(crate) path: Utf8PathBuf,
    pub(crate) sha256: RunObservation<String, ArtifactReadFailure>,
}

#[derive(Clone, Debug, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ArtifactReadFailure {
    #[error("Cannot open the artifact: {source}")]
    Open {
        #[source]
        source: ObservedIoError,
    },
    #[error("Cannot read the artifact: {source}")]
    Read {
        #[source]
        source: ObservedIoError,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize)]
#[error("{message}")]
pub(crate) struct ObservedIoError {
    pub(crate) category: String,
    pub(crate) os_code: Option<i32>,
    pub(crate) message: String,
}

impl From<io::Error> for ObservedIoError {
    fn from(error: io::Error) -> Self {
        Self {
            category: format!("{:?}", error.kind()),
            os_code: error.raw_os_error(),
            message: error.to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RunProvenance {
    pub(crate) source: SourceProvenance,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) artifacts: Vec<ArtifactDigest>,
}
