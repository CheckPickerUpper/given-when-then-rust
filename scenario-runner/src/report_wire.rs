use std::fmt;
use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use given_when_then::expectation::AssertionPolarity;
use given_when_then_names::steps::{AdditionalStepLabel, StepPhase};
use given_when_then_names::{Tag, is_lower_snake_case};
use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::provenance_wire::{RunProvenance, RunnerExit};
use crate::settings_file::ResolvedSettings;
use crate::source_frame::{FramedPosition, SourcePosition};

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct ReportBehaviorId(String);

impl ReportBehaviorId {
    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ReportBehaviorId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Error)]
#[error(
    "Invalid behavior ID {value:?}. Use a dotted lower snake case ID such as checkout.member_discount"
)]
pub(crate) struct ReportBehaviorIdRefusal {
    pub(crate) value: String,
}

impl TryFrom<String> for ReportBehaviorId {
    type Error = ReportBehaviorIdRefusal;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !value.contains('.') || !value.split('.').all(is_lower_snake_case) {
            return Err(ReportBehaviorIdRefusal { value });
        }
        Ok(Self(value))
    }
}

impl From<ReportBehaviorId> for String {
    fn from(id: ReportBehaviorId) -> Self {
        id.0
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct ExampleKey(String);

impl ExampleKey {
    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ExampleKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Error)]
pub(crate) enum ExampleKeyRefusal {
    #[error("Invalid example key: example key cannot be empty")]
    Empty,
    #[error("Invalid example key {key:?}: contains '/' at character {position}")]
    ContainsSlash { key: String, position: usize },
    #[error(
        "Invalid example key {key:?}: contains whitespace {character:?} at character {position}"
    )]
    ContainsWhitespace {
        key: String,
        position: usize,
        character: char,
    },
    #[error(
        "Invalid example key {key:?}: contains control character {character:?} at character {position}"
    )]
    ContainsControlCharacter {
        key: String,
        position: usize,
        character: char,
    },
}

impl TryFrom<String> for ExampleKey {
    type Error = ExampleKeyRefusal;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        if key.is_empty() {
            return Err(ExampleKeyRefusal::Empty);
        }
        for (position, character) in key.chars().enumerate() {
            if character == '/' {
                return Err(ExampleKeyRefusal::ContainsSlash { key, position });
            }
            if character.is_whitespace() || character == '\u{feff}' {
                return Err(ExampleKeyRefusal::ContainsWhitespace {
                    key,
                    position,
                    character,
                });
            }
            if character.is_control() {
                return Err(ExampleKeyRefusal::ContainsControlCharacter {
                    key,
                    position,
                    character,
                });
            }
        }
        Ok(Self(key))
    }
}

impl From<ExampleKey> for String {
    fn from(key: ExampleKey) -> Self {
        key.0
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportCaseAddress {
    Single {
        behavior: ReportBehaviorId,
    },
    Example {
        behavior: ReportBehaviorId,
        key: ExampleKey,
    },
}

impl fmt::Display for ReportCaseAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Single { behavior } => behavior.fmt(formatter),
            Self::Example { behavior, key } => write!(formatter, "{behavior}/{key}"),
        }
    }
}

pub(crate) const REPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunReport {
    pub(crate) schema_version: u32,
    pub(crate) run: ReportRun,
    pub(crate) settings: ResolvedSettings,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) matchers: Vec<CatalogMatcher>,
    pub(crate) features: Vec<ReportFeature>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportRun {
    pub(crate) id: String,
    pub(crate) started_at: Timestamp,
    pub(crate) finished_at: Timestamp,
    pub(crate) workspace: Utf8PathBuf,
    pub(crate) runner: RunnerInfo,
    pub(crate) exit: RunnerExit,
    pub(crate) provenance: RunProvenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) filters: Option<AppliedFilters>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) timings: Vec<RunTiming>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) details: Vec<RunDetail>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<RunOutputBlock>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunnerInfo {
    pub(crate) name: String,
    pub(crate) command: Vec<String>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) arguments: Vec<String>,
    pub(crate) unit_label: String,
    pub(crate) language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unexpected_pass_hint: Option<String>,
    #[serde(default = "null_json_value", skip_serializing_if = "Value::is_null")]
    pub(crate) metadata: Value,
}

fn null_json_value() -> Value {
    Value::Null
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct AppliedFilters {
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) behaviors: Vec<String>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) features: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunTiming {
    pub(crate) label: String,
    pub(crate) duration_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunDetail {
    pub(crate) label: String,
    pub(crate) value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunOutputBlock {
    pub(crate) label: String,
    pub(crate) text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct CatalogMatcher {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) explanation: String,
    pub(crate) example: String,
    pub(crate) source: WireMatcherSource,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireMatcherSource {
    BuiltIn,
    Declared {
        container: String,
        position: SourcePosition,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportFeature {
    pub(crate) name: String,
    pub(crate) sections: Vec<ReportFeatureSection>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportFeatureSection {
    Scenario {
        scenario: Box<ReportScenario>,
    },
    Rule {
        name: String,
        scenarios: Vec<ReportScenario>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportScenario {
    pub(crate) behavior: ReportBehaviorId,
    pub(crate) sentence: String,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<Tag>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) unit: String,
    pub(crate) body: ReportScenarioBody,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportScenarioBody {
    ToDo,
    Cases(Box<ReportScenarioCases>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportScenarioCases {
    pub(crate) steps: WireScenarioSteps,
    pub(crate) cases: ReportCaseSet,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportCaseSet {
    Single { case: Box<ReportCase> },
    Examples { rows: Vec<ReportExampleCase> },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportExampleCase {
    pub(crate) key: ExampleKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) values: Option<Map<String, Value>>,
    pub(crate) steps: WireScenarioSteps,
    pub(crate) case: ReportCase,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportCase {
    pub(crate) native_name: String,
    pub(crate) rerun_command: ReportRerunCommand,
    pub(crate) outcome: ReportCaseOutcome,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportRerunCommand {
    Ready { command: String },
    Unavailable { reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ReportAttemptSequence {
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) earlier: Vec<CaseAttempt>,
    pub(crate) latest: CaseAttempt,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ReportCaseOutcome {
    NotRun {
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default)]
        authored_skip: bool,
    },
    Ran {
        attempts: Box<ReportAttemptSequence>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flaky_rejection: Option<FlakyRejection>,
    },
    Incomplete {
        summary: String,
        #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
        earlier_attempts: Vec<CaseAttempt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<AttemptOutput>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace: Option<InterruptedStepTrace>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct CaseAttempt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) number: Option<NonZeroUsize>,
    pub(crate) duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) completed_at: Option<Timestamp>,
    pub(crate) output: AttemptOutput,
    pub(crate) result: AttemptResult,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptOutput {
    Captured { stdout: String, stderr: String },
    Merged { text: String },
    NotCaptured { reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptResult {
    Passed,
    NotYetProven {
        step: WireStepRef,
        assertion: AssertionFailure,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        because: Option<String>,
    },
    UnexpectedPass {
        step: WireStepRef,
        assertion: AssertionFailure,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        because: Option<String>,
    },
    Failed {
        failure: AttemptFailure,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AttemptFailure {
    Assertions {
        step: WireStepRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        declaration: Option<FramedPosition>,
        assertions: Vec<AssertionFailure>,
    },
    Panic {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<WireStepRef>,
        message: String,
        location: WirePanicLocation,
    },
    Interrupted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<WireStepRef>,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace: Option<InterruptedStepTrace>,
    },
    UnknownStep {
        summary: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct InterruptedStepFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) function: Option<String>,
    pub(crate) position: FramedPosition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct InterruptedStepTrace {
    pub(crate) frames: Vec<InterruptedStepFrame>,
    #[serde(
        default,
        deserialize_with = "deserialize_omitted_frames",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) omitted_frames: Option<NonZeroUsize>,
}

fn deserialize_omitted_frames<'input, Decoder>(
    deserializer: Decoder,
) -> Result<Option<NonZeroUsize>, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    let count = Option::<usize>::deserialize(deserializer)?;
    Ok(count.and_then(NonZeroUsize::new))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct AssertionFailure {
    pub(crate) kind: AssertionFailureKind,
    pub(crate) matcher_id: String,
    pub(crate) matcher_label: String,
    pub(crate) polarity: AssertionPolarity,
    pub(crate) expected: String,
    pub(crate) received: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) position: Option<FramedPosition>,
    pub(crate) call_site: WireCallSite,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AssertionFailureKind {
    Mismatch,
    Refused {
        reason: String,
    },
    UnconfirmedMark {
        expected_to_fail: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireCallSite {
    InStep,
    Called {
        position: FramedPosition,
    },
    NotFound {
        reason: String,
        #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
        frames: Vec<SourcePosition>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WirePanicLocation {
    At {
        position: FramedPosition,
        call_site: WireCallSite,
    },
    Missing {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct WireScenarioSteps {
    pub(crate) given: WirePhaseSteps,
    pub(crate) when: WirePhaseSteps,
    pub(crate) then: WirePhaseSteps,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct WirePhaseSteps {
    pub(crate) primary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) additional: Vec<WireAdditionalStep>,
}

impl<'input> Deserialize<'input> for WirePhaseSteps {
    fn deserialize<Decoder>(deserializer: Decoder) -> Result<Self, Decoder::Error>
    where
        Decoder: Deserializer<'input>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SavedPhaseSteps {
            PrimaryOnly(String),
            Expanded {
                primary: String,
                #[serde(default = "Vec::new")]
                additional: Vec<WireAdditionalStep>,
            },
        }
        match SavedPhaseSteps::deserialize(deserializer)? {
            SavedPhaseSteps::PrimaryOnly(primary) => Ok(Self {
                primary,
                additional: Vec::new(),
            }),
            SavedPhaseSteps::Expanded {
                primary,
                additional,
            } => Ok(Self {
                primary,
                additional,
            }),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct WireAdditionalStep {
    pub(crate) label: AdditionalStepLabel,
    pub(crate) sentence: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct FlakyRejection {
    pub(crate) message: String,
}
