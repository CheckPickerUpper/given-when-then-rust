//! Native test attempts written to the run's result directory.

mod native_step_trace;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fmt::{self, Display};
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, Location, RefUnwindSafe};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use given_when_then_names::steps::AdditionalStepLabel;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::expectation::{ExpectationFailure, RefusedExpectation, UnexpectedPassAssertion};
use crate::json_file::{JsonFileFailure, publish_json_file};
use crate::panic_call_site_resolution::resolve_step_call_site;
use crate::panic_location::{
    AssertionLocation, PanicLocation, SourcePosition, StepCallSite, enter_scenario_body,
    install_panic_location_hook, set_active_step,
};

pub use given_when_then_names::steps::{
    PhaseOccurrence, RecordedStep, RecordedStepPosition, StepAddress, StepPhase, StepPosition,
};
pub use native_step_trace::{InterruptedStepFrame, InterruptedStepTrace, NativeStepTrace};

/// Identifies a native test by the same values as its catalog entry.
/// Displays the stable case key as the behavior ID or as `behavior/key` for an example.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioCase<Text = &'static str> {
    Single { behavior: Text },
    Example { behavior: Text, key: Text },
}

impl<Text: AsRef<str>> Display for ScenarioCase<Text> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Single { behavior } => formatter.write_str(behavior.as_ref()),
            Self::Example { behavior, key } => {
                write!(formatter, "{}/{}", behavior.as_ref(), key.as_ref())
            }
        }
    }
}

impl From<ScenarioCase<&str>> for ScenarioCase<String> {
    fn from(case: ScenarioCase<&str>) -> Self {
        match case {
            ScenarioCase::Single { behavior } => Self::Single {
                behavior: behavior.to_owned(),
            },
            ScenarioCase::Example { behavior, key } => Self::Example {
                behavior: behavior.to_owned(),
                key: key.to_owned(),
            },
        }
    }
}

/// The text or structured comparison a panic carried.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PanicMessage {
    Expectation(ExpectationFailure),
    RefusedExpectation(RefusedExpectation),
    Text { text: String },
    NotText,
}

impl PanicMessage {
    /// Reads an expectation failure or the text ordinary Rust assertions put in the payload.
    pub(crate) fn from_payload(payload: &(dyn Any + Send)) -> Self {
        // std returns the panic payload as `Box<dyn Any + Send>` and offers no other reader.
        if let Some(refusal) = payload.downcast_ref::<RefusedExpectation>() {
            return Self::RefusedExpectation(refusal.clone());
        }
        #[cfg(feature = "tokio")]
        if let Some(refusal) = payload.downcast_ref::<crate::tokio_scenario::TokioRuntimeRefusal>()
        {
            return Self::Text {
                text: refusal.to_string(),
            };
        }
        match (
            payload.downcast_ref::<ExpectationFailure>(),
            payload.downcast_ref::<&'static str>(),
            payload.downcast_ref::<String>(),
        ) {
            (Some(failure), _, _) => Self::Expectation(failure.clone()),
            (None, Some(text), _) => Self::Text {
                text: (*text).to_owned(),
            },
            (None, None, Some(text)) => Self::Text { text: text.clone() },
            (None, None, None) => Self::NotText,
        }
    }
}

/// Whether a scenario entered a declared step before it panicked.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "Option<RecordedStep>", into = "Option<RecordedStep>")]
pub enum PanicStep {
    BeforeGiven,
    InStep(RecordedStep),
}

impl From<Option<RecordedStep>> for PanicStep {
    fn from(step: Option<RecordedStep>) -> Self {
        match step {
            None => Self::BeforeGiven,
            Some(step) => Self::InStep(step),
        }
    }
}

impl From<PanicStep> for Option<RecordedStep> {
    fn from(step: PanicStep) -> Self {
        match step {
            PanicStep::BeforeGiven => None,
            PanicStep::InStep(step) => Some(step),
        }
    }
}

impl Display for PanicStep {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeGiven => formatter.write_str("before Given"),
            Self::InStep(step) => step.fmt(formatter),
        }
    }
}

/// The progress of a scenario when it panicked, what the panic said, and where it happened.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Panic<Position = SourcePosition> {
    pub step: PanicStep,
    pub message: PanicMessage,
    pub location: PanicLocation<Position>,
}

impl<Position> Panic<Position> {
    /// The same panic with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, map: impl FnMut(Position) -> Next) -> Panic<Next> {
        Panic {
            step: self.step,
            message: self.message,
            location: self.location.map_position(map),
        }
    }
}

/// Why text cannot be an expected-failure reason.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("An expected-failure reason cannot be blank, got {value:?}")]
pub struct BlankExpectedFailureReason {
    pub value: String,
}

/// A non-blank, trimmed explanation for why a comparison is marked to fail.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ExpectedFailureReason(String);

impl ExpectedFailureReason {
    /// The trimmed explanation text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ExpectedFailureReason {
    type Error = BlankExpectedFailureReason;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(BlankExpectedFailureReason { value });
        }
        if trimmed.len() == value.len() {
            return Ok(Self(value));
        }
        Ok(Self(trimmed.to_owned()))
    }
}

impl Display for ExpectedFailureReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn deserialize_optional_reason<'input, Decoder>(
    decoder: Decoder,
) -> Result<Option<ExpectedFailureReason>, Decoder::Error>
where
    Decoder: serde::Deserializer<'input>,
{
    let Some(text) = Option::<String>::deserialize(decoder)? else {
        return Ok(None);
    };
    match ExpectedFailureReason::try_from(text) {
        Ok(reason) => Ok(Some(reason)),
        Err(BlankExpectedFailureReason { .. }) => Ok(None),
    }
}

/// A comparison marked `.failing()` in `Then` that mismatched as expected.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExpectedFailure<Position = SourcePosition> {
    #[serde(default)]
    pub step: RecordedStepPosition,
    pub failure: ExpectationFailure,
    pub location: AssertionLocation<Position>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_reason",
        skip_serializing_if = "Option::is_none"
    )]
    pub because: Option<ExpectedFailureReason>,
}

impl<Position> ExpectedFailure<Position> {
    /// The same expected failure with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, map: impl FnMut(Position) -> Next) -> ExpectedFailure<Next> {
        ExpectedFailure {
            step: self.step,
            failure: self.failure,
            location: self.location.map_position(map),
            because: self.because,
        }
    }
}

/// A comparison marked `.failing()` in `Then` that passed instead of failing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UnexpectedPass<Position = SourcePosition> {
    #[serde(default)]
    pub step: RecordedStepPosition,
    pub assertion: UnexpectedPassAssertion,
    pub location: AssertionLocation<Position>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_reason",
        skip_serializing_if = "Option::is_none"
    )]
    pub because: Option<ExpectedFailureReason>,
}

impl<Position> UnexpectedPass<Position> {
    /// The same unexpected pass with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, map: impl FnMut(Position) -> Next) -> UnexpectedPass<Next> {
        UnexpectedPass {
            step: self.step,
            assertion: self.assertion,
            location: self.location.map_position(map),
            because: self.because,
        }
    }
}

/// The typed unwind payload when a `.failing()` comparison in `Then` passes and the case finishes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnexpectedPassFailure<Position = SourcePosition> {
    pub case: ScenarioCase<String>,
    pub unexpected_pass: UnexpectedPass<Position>,
}

impl<Position: Display> Display for UnexpectedPassFailure<Position> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.case {
            ScenarioCase::Single { behavior } => write!(
                formatter,
                "scenario `{behavior}` unexpectedly passed at {}\n\n{}\n\nRemove `.failing()` if this behavior is now implemented.",
                self.unexpected_pass.location.position, self.unexpected_pass.assertion
            ),
            ScenarioCase::Example { behavior, key } => write!(
                formatter,
                "scenario `{behavior}` (example `{key}`) unexpectedly passed at {}\n\n{}\n\nRemove `.failing()` if this behavior is now implemented.",
                self.unexpected_pass.location.position, self.unexpected_pass.assertion
            ),
        }
    }
}

/// The steps a native runner observed before it lost step-level evidence.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScenarioProgress {
    BeforeStep { step: StepAddress },
    InStep { step: StepAddress },
    SkippedStep { step: StepAddress },
    AllStepsPassed,
}

/// A native comparison that failed, was refused, or reported an unconfirmed mark.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NativeAssertion<Position> {
    Mismatch {
        comparison: ExpectationFailure,
        position: Position,
        /// The step line that called a helper holding the comparison; a report saved before
        /// native assertions carried one records none.
        #[serde(default = "StepCallSite::not_recorded")]
        call_site: StepCallSite<Position>,
    },
    Refused {
        comparison: ExpectationFailure,
        reason: String,
        position: Position,
        #[serde(default = "StepCallSite::not_recorded")]
        call_site: StepCallSite<Position>,
    },
    Marked {
        step: RecordedStep,
        result: NativeMark,
        comparison: ExpectationFailure,
        position: Position,
        #[serde(default = "StepCallSite::not_recorded")]
        call_site: StepCallSite<Position>,
    },
}

/// What a native marked assertion reported before the runner confirmed its case outcome.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeMark {
    ExpectedMismatch,
    UnexpectedPass,
}

impl<Position> NativeAssertion<Position> {
    /// The assertion with its original source evidence mapped to a report position.
    pub fn map_position<Next>(
        self,
        mut map: impl FnMut(Position) -> Next,
    ) -> NativeAssertion<Next> {
        match self {
            Self::Mismatch {
                comparison,
                position,
                call_site,
            } => NativeAssertion::Mismatch {
                comparison,
                position: map(position),
                call_site: call_site.map_position(&mut map),
            },
            Self::Refused {
                comparison,
                reason,
                position,
                call_site,
            } => NativeAssertion::Refused {
                comparison,
                reason,
                position: map(position),
                call_site: call_site.map_position(&mut map),
            },
            Self::Marked {
                step,
                result,
                comparison,
                position,
                call_site,
            } => NativeAssertion::Marked {
                step,
                result,
                comparison,
                position: map(position),
                call_site: call_site.map_position(&mut map),
            },
        }
    }
}

/// A native test failed without producing a recorded Rust panic.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    bound(deserialize = "Position: Deserialize<'de>")
)]
pub enum NativeFailure<Position> {
    StepFailed {
        step: StepAddress,
        declaration: Position,
        #[serde(default, skip_serializing_if = "NativeStepTrace::is_not_recorded")]
        trace: NativeStepTrace<Position>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        assertions: Vec<NativeAssertion<Position>>,
    },
    UnknownStep {
        progress: ScenarioProgress,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        assertions: Vec<NativeAssertion<Position>>,
    },
}

impl<Position> NativeFailure<Position> {
    fn map_position<Next>(self, mut map: impl FnMut(Position) -> Next) -> NativeFailure<Next> {
        match self {
            Self::StepFailed {
                step,
                declaration,
                trace,
                assertions,
            } => NativeFailure::StepFailed {
                step,
                declaration: map(declaration),
                trace: trace.map_position(&mut map),
                assertions: assertions
                    .into_iter()
                    .map(|assertion| assertion.map_position(&mut map))
                    .collect(),
            },
            Self::UnknownStep {
                progress,
                assertions,
            } => NativeFailure::UnknownStep {
                progress,
                assertions: assertions
                    .into_iter()
                    .map(|assertion| assertion.map_position(&mut map))
                    .collect(),
            },
        }
    }
}

/// How one attempt of a generated native test finished.
#[derive(
    Clone, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display, strum::IntoStaticStr,
)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttemptOutcome<Position = SourcePosition> {
    Passed,
    Skipped {
        reason: String,
    },
    NotYetProven(Box<ExpectedFailure<Position>>),
    UnexpectedPass(Box<UnexpectedPass<Position>>),
    Panicked(Box<Panic<Position>>),
    Failed {
        failure: Box<NativeFailure<Position>>,
    },
}

impl<Position> AttemptOutcome<Position> {
    /// The same outcome with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, map: impl FnMut(Position) -> Next) -> AttemptOutcome<Next> {
        match self {
            Self::Passed => AttemptOutcome::Passed,
            Self::Skipped { reason } => AttemptOutcome::Skipped { reason },
            Self::NotYetProven(expected_failure) => {
                AttemptOutcome::NotYetProven(Box::new(expected_failure.map_position(map)))
            }
            Self::UnexpectedPass(unexpected_pass) => {
                AttemptOutcome::UnexpectedPass(Box::new(unexpected_pass.map_position(map)))
            }
            Self::Panicked(panic) => AttemptOutcome::Panicked(Box::new(panic.map_position(map))),
            Self::Failed { failure } => AttemptOutcome::Failed {
                failure: Box::new(failure.map_position(map)),
            },
        }
    }
}

/// One finished attempt of a native test, as saved in the run's result directory.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ScenarioRecord<Text = &'static str, Position = SourcePosition> {
    pub case: ScenarioCase<Text>,
    pub outcome: AttemptOutcome<Position>,
    #[serde(default)]
    pub attempt: AttemptNumber,
    pub duration: Duration,
    pub completed_at: Timestamp,
}

/// The attempt number recorded by the runner, or the evidence available without one.
#[derive(Clone, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttemptNumber {
    #[default]
    Unnumbered,
    Nextest {
        number: NonZeroUsize,
    },
    InvalidNextest {
        value: OsString,
    },
    Go {
        number: NonZeroUsize,
    },
    Gleam {
        number: NonZeroUsize,
    },
    Odin {
        number: NonZeroUsize,
    },
}

impl<Text, Position> ScenarioRecord<Text, Position> {
    /// The same attempt with each saved panic position replaced by what `map` makes of it.
    pub fn map_position<Next>(
        self,
        map: impl FnMut(Position) -> Next,
    ) -> ScenarioRecord<Text, Next> {
        ScenarioRecord {
            case: self.case,
            outcome: self.outcome.map_position(map),
            attempt: self.attempt,
            duration: self.duration,
            completed_at: self.completed_at,
        }
    }
}

/// The step a running scenario is in, moved forward by the generated test.
#[doc(hidden)]
pub struct StepTracker {
    source: ScenarioSource,
    failing_comparison: RefCell<Option<RecordedFailingComparison>>,
}

/// Advances Then steps for the generated test and lends each one its check.
#[doc(hidden)]
pub struct ThenStepTracker<'run> {
    check: ThenCheck<'run>,
}

/// Starts expectations in a Then step. Pass it by reference to helpers that use `.failing()`.
pub struct ThenCheck<'run> {
    run: &'run StepTracker,
    step: Cell<ThenStep>,
}

// Only the generated tracker advances the step. Assertions publish a complete
// comparison in one write, with all user code outside the slot borrow.
impl RefUnwindSafe for ThenCheck<'_> {}

#[derive(Clone, Copy)]
struct ThenStep {
    position: RecordedStepPosition,
    lines: StepLines,
}

pub(crate) enum RecordedFailingComparison {
    Mismatched(Box<ExpectedFailure>),
    Passed(Box<UnexpectedPass>),
}

impl RecordedFailingComparison {
    fn position(&self) -> &SourcePosition {
        match self {
            Self::Mismatched(failure) => &failure.location.position,
            Self::Passed(pass) => &pass.location.position,
        }
    }
}

/// The source file containing a generated scenario's steps.
#[derive(Clone, Copy, Debug)]
pub struct ScenarioSource {
    pub file: &'static str,
}

/// The inclusive source lines of a step block's opening and closing braces.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StepLines {
    pub first: u32,
    pub last: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum StepProgress {
    BeforeGiven,
    Entered {
        step: RecordedStep,
        lines: StepLines,
    },
}

impl StepTracker {
    /// Marks the start of the next step's statements.
    pub fn enter(&self, step: RecordedStep, lines: StepLines) {
        set_active_step(step, lines);
    }

    /// Marks the start of Then and gives the generated test its phase tracker.
    #[must_use]
    pub fn enter_then(&self, lines: StepLines) -> ThenStepTracker<'_> {
        let position = RecordedStepPosition::Primary;
        self.enter(RecordedStep::then(position), lines);
        ThenStepTracker {
            check: ThenCheck {
                run: self,
                step: Cell::new(ThenStep { position, lines }),
            },
        }
    }
}

impl ThenStepTracker<'_> {
    /// Marks the start of an And or But after Then.
    pub fn enter_additional(
        &self,
        ordinal: NonZeroUsize,
        label: AdditionalStepLabel,
        lines: StepLines,
    ) {
        let position = RecordedStepPosition::Additional { ordinal, label };
        self.check.run.enter(RecordedStep::then(position), lines);
        self.check.step.set(ThenStep { position, lines });
    }

    /// The check the generated test binds for the current step.
    #[must_use]
    pub const fn check(&self) -> &ThenCheck<'_> {
        &self.check
    }
}

impl ThenCheck<'_> {
    pub(crate) fn assertion_location(
        &self,
        caller: &Location<'_>,
    ) -> (RecordedStepPosition, AssertionLocation) {
        let step = self.step.get();
        let position = SourcePosition::from(caller);
        let call_site = resolve_step_call_site(&position, self.run.source, step.lines);
        (
            step.position,
            AssertionLocation {
                position,
                call_site,
            },
        )
    }

    pub(crate) fn first_failing_position(&self) -> Option<SourcePosition> {
        self.run
            .failing_comparison
            .borrow()
            .as_ref()
            .map(|comparison| comparison.position().clone())
    }

    pub(crate) fn record_failing(
        &self,
        comparison: RecordedFailingComparison,
    ) -> Result<(), SourcePosition> {
        let mut slot = self.run.failing_comparison.borrow_mut();
        if let Some(first) = slot.as_ref() {
            return Err(first.position().clone());
        }
        *slot = Some(comparison);
        Ok(())
    }
}

/// The environment variable that names the directory a run saves its attempts in.
#[doc(hidden)]
pub const RECORD_DIRECTORY_VARIABLE: &str = "GIVEN_WHEN_THEN_RECORD_DIR";

/// The recording opt-in that lets the nextest wrapper use native attempt numbers.
#[doc(hidden)]
pub const RECORD_NEXTEST_ATTEMPT_VARIABLE: &str = "GIVEN_WHEN_THEN_RECORD_NEXTEST_ATTEMPT";

#[doc(hidden)]
pub const RECORD_NEXTEST_ATTEMPT_MARKER: &str = "1";

/// Runs a scenario's statements as the body of its native test and records the attempt
/// when [`RECORD_DIRECTORY_VARIABLE`] names the run's result directory.
///
/// A panic in the statements is recorded with the step it happened in and then
/// continues to the test harness.
///
/// # Errors
/// Returns a refusal naming the attempt if its result cannot be saved.
#[doc(hidden)]
pub fn run_scenario(
    case: ScenarioCase,
    source: ScenarioSource,
    body: impl FnOnce(&StepTracker),
) -> Result<(), ScenarioRecordRefusal> {
    run_scenario_in(ScenarioRecording::from_environment(case), source, body)
}

fn run_scenario_in(
    recording: ScenarioRecording,
    source: ScenarioSource,
    body: impl FnOnce(&StepTracker),
) -> Result<(), ScenarioRecordRefusal> {
    let steps = StepTracker {
        source,
        failing_comparison: RefCell::new(None),
    };
    install_panic_location_hook();
    let scope = enter_scenario_body();
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        body(&steps);
    }));
    let finished = scope.finish();
    match result {
        Ok(()) => match steps.failing_comparison.into_inner() {
            None => recording.finish(AttemptOutcome::Passed),
            Some(RecordedFailingComparison::Mismatched(expected_failure)) => {
                recording.finish(AttemptOutcome::NotYetProven(expected_failure))
            }
            Some(RecordedFailingComparison::Passed(unexpected_pass)) => {
                let case = ScenarioCase::from(recording.case);
                recording.finish(AttemptOutcome::UnexpectedPass(unexpected_pass.clone()))?;
                let failure = UnexpectedPassFailure {
                    case,
                    unexpected_pass: *unexpected_pass,
                };
                eprintln!("{failure}");
                std::panic::resume_unwind(Box::new(failure))
            }
        },
        Err(payload) => {
            let step = match finished.progress {
                StepProgress::BeforeGiven => PanicStep::BeforeGiven,
                StepProgress::Entered { step, .. } => PanicStep::InStep(step),
            };
            let location = finished.resolve_panic_location(source);
            recording.finish(AttemptOutcome::Panicked(Box::new(Panic {
                step,
                message: PanicMessage::from_payload(payload.as_ref()),
                location,
            })))?;
            std::panic::resume_unwind(payload)
        }
    }
}

/// A native test finished but its result could not be saved.
#[doc(hidden)]
#[derive(Debug, Error)]
#[error("Cannot save the scenario attempt {record:?}: {source}")]
pub struct ScenarioRecordRefusal {
    record: ScenarioRecord,
    #[source]
    source: Box<JsonFileFailure>,
}

/// An attempt whose result is captured when the runner requests recording.
struct ScenarioRecording {
    case: ScenarioCase,
    destination: Option<RecordDestination>,
}

struct RecordDestination {
    directory: PathBuf,
    started: Instant,
    attempt: AttemptNumber,
}

impl ScenarioRecording {
    /// Uses the run's output directory, when [`RECORD_DIRECTORY_VARIABLE`] is set.
    fn from_environment(case: ScenarioCase) -> Self {
        Self::new(
            case,
            std::env::var_os(RECORD_DIRECTORY_VARIABLE).map(PathBuf::from),
            native_attempt_number(),
        )
    }

    fn new(case: ScenarioCase, directory: Option<PathBuf>, attempt: AttemptNumber) -> Self {
        let destination = directory.map(|directory| RecordDestination {
            directory,
            started: Instant::now(),
            attempt,
        });
        Self { case, destination }
    }

    /// Publishes the completed attempt as a JSON file.
    ///
    /// # Errors
    /// Returns a refusal naming the case and path if writing the result fails.
    fn finish(self, outcome: AttemptOutcome) -> Result<(), ScenarioRecordRefusal> {
        let Some(destination) = self.destination else {
            return Ok(());
        };
        let record = ScenarioRecord {
            case: self.case,
            outcome,
            attempt: destination.attempt,
            duration: destination.started.elapsed(),
            completed_at: Timestamp::now(),
        };
        publish_json_file(&destination.directory, "scenario-", &record).map_err(|source| {
            ScenarioRecordRefusal {
                record,
                source: Box::new(source),
            }
        })
    }
}

fn native_attempt_number() -> AttemptNumber {
    let Some(marker) = std::env::var_os(RECORD_NEXTEST_ATTEMPT_VARIABLE) else {
        return AttemptNumber::Unnumbered;
    };
    if marker != RECORD_NEXTEST_ATTEMPT_MARKER {
        return AttemptNumber::Unnumbered;
    }
    match std::env::var("NEXTEST_ATTEMPT") {
        Ok(value) => match value.parse::<NonZeroUsize>() {
            Ok(number) => AttemptNumber::Nextest { number },
            Err(_) => AttemptNumber::InvalidNextest {
                value: value.into(),
            },
        },
        Err(std::env::VarError::NotPresent) => AttemptNumber::Unnumbered,
        Err(std::env::VarError::NotUnicode(value)) => AttemptNumber::InvalidNextest { value },
    }
}

#[cfg(test)]
mod matcher_fixtures;

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::panic::AssertUnwindSafe;
    use std::path::{Path, PathBuf};

    use super::{
        AttemptNumber, ScenarioCase, ScenarioRecord, ScenarioRecording, ScenarioSource, StepLines,
    };

    const SOURCE: ScenarioSource = ScenarioSource { file: file!() };

    fn read_attempt(directory: &Path) -> ScenarioRecord<String> {
        let [entry] = fs::read_dir(directory)
            .expect("The result directory can be read")
            .collect::<Vec<_>>()
            .try_into()
            .expect("One attempt is saved");
        serde_json::from_reader(
            fs::File::open(entry.expect("The attempt has a file").path())
                .expect("The result file can be opened"),
        )
        .expect("The result file is a saved attempt")
    }

    #[test]
    fn a_panicked_example_and_its_passing_retry_keep_separate_records() {
        use super::{AttemptOutcome, run_scenario_in};
        use crate::panic_location::{CallSiteNotFound, PanicLocation, StepCallSite};

        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
        let example = ScenarioCase::Example {
            behavior: "checkout.member_discount",
            key: "large_order",
        };
        let attempt = || {
            ScenarioRecording::new(
                example,
                Some(run.path().to_owned()),
                AttemptNumber::Unnumbered,
            )
        };

        let first = std::panic::catch_unwind(|| {
            run_scenario_in(attempt(), SOURCE, |_| panic!("The first attempt fails"))
        });
        assert!(first.is_err(), "The first attempt panics");
        run_scenario_in(attempt(), SOURCE, |_| {}).expect("The retry is recorded");

        let mut outcomes: Vec<_> = fs::read_dir(run.path())
            .expect("The result directory can be read")
            .map(|entry| {
                let path = entry.expect("The attempt has a file").path();
                assert_eq!(path.extension(), Some(OsStr::new("json")));
                let record: ScenarioRecord<String> = serde_json::from_reader(
                    fs::File::open(path).expect("The result file can be opened"),
                )
                .expect("The result file contains complete JSON");
                assert_eq!(
                    record.case,
                    ScenarioCase::Example {
                        behavior: "checkout.member_discount".to_owned(),
                        key: "large_order".to_owned(),
                    }
                );
                match record.outcome {
                    AttemptOutcome::Passed => "passed",
                    AttemptOutcome::Skipped { .. }
                    | AttemptOutcome::NotYetProven(_)
                    | AttemptOutcome::UnexpectedPass(_)
                    | AttemptOutcome::Failed { .. } => {
                        panic!("Neither attempt uses `.failing()`")
                    }
                    AttemptOutcome::Panicked(panic) => {
                        match panic.location {
                            PanicLocation::At { call_site, .. } => match call_site {
                                StepCallSite::NotFound(CallSiteNotFound::StepNotEntered {
                                    scenario_file,
                                    frames,
                                }) => {
                                    assert_eq!(scenario_file.as_str(), SOURCE.file);
                                    assert!(
                                        !frames.is_empty(),
                                        "The captured physical frames are retained"
                                    );
                                }
                                StepCallSite::InStep
                                | StepCallSite::Called(_)
                                | StepCallSite::NotFound(
                                    CallSiteNotFound::NotRecordedByRunner
                                    | CallSiteNotFound::NoMatchingFrame { .. },
                                ) => panic!("The panic preceded the first step"),
                            },
                            PanicLocation::Missing(reason) => {
                                panic!("The scenario panic is observed: {reason:?}")
                            }
                        }
                        "panicked"
                    }
                }
            })
            .collect();
        outcomes.sort_unstable();
        assert_eq!(outcomes, ["panicked", "passed"]);
    }

    #[test]
    fn a_then_step_that_panics_saves_the_step_the_message_and_where_it_panicked() {
        use super::{
            AttemptOutcome, Panic, PanicMessage, PanicStep, RecordedStep, StepPhase,
            run_scenario_in,
        };
        use crate::panic_location::{PanicLocation, SourcePosition, StepCallSite};

        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
        let case = ScenarioCase::Single {
            behavior: "checkout.member_discount",
        };
        let recording =
            ScenarioRecording::new(case, Some(run.path().to_owned()), AttemptNumber::Unnumbered);
        let mut panic_line = 0;

        let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_scenario_in(recording, SOURCE, |steps| {
                const FIRST_LINE: u32 = line!() - 1;
                const LAST_LINE: u32 = FIRST_LINE + 12;
                let lines = StepLines {
                    first: FIRST_LINE,
                    last: LAST_LINE,
                };
                steps.enter(RecordedStep::primary(StepPhase::When), lines);
                steps.enter(RecordedStep::primary(StepPhase::Then), lines);
                let discount = 999;
                panic_line = line!() + 1;
                panic!("expected 1000, got {discount}");
            })
        }));

        assert!(unwound.is_err(), "The panic reaches the test harness");
        let record = read_attempt(run.path());
        assert_eq!(
            record.outcome,
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Text {
                    text: "expected 1000, got 999".to_owned(),
                },
                location: PanicLocation::At {
                    position: SourcePosition {
                        file: file!().into(),
                        line: panic_line,
                        column: 17,
                    },
                    call_site: StepCallSite::InStep,
                },
            }))
        );
    }

    #[test]
    fn a_failed_expectation_saves_expected_received_and_the_callers_line() {
        use super::{
            AttemptOutcome, Panic, PanicMessage, PanicStep, RecordedStep, StepPhase,
            run_scenario_in,
        };
        use crate::expectation::ExpectationFailure;
        use crate::panic_location::{PanicLocation, SourcePosition, StepCallSite};

        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
        let recording = ScenarioRecording::new(
            ScenarioCase::Single {
                behavior: "checkout.member_discount",
            },
            Some(run.path().to_owned()),
            AttemptNumber::Unnumbered,
        );
        let mut expectation_line = 0;
        let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_scenario_in(recording, SOURCE, |steps| {
                const FIRST_LINE: u32 = line!() - 1;
                const LAST_LINE: u32 = FIRST_LINE + 12;
                steps.enter(
                    RecordedStep::primary(StepPhase::Then),
                    StepLines {
                        first: FIRST_LINE,
                        last: LAST_LINE,
                    },
                );
                expectation_line = line!() + 1;
                crate::expect(1000).to_equal(1001);
            })
        }));
        assert!(unwound.is_err(), "The panic reaches the test harness");
        let record = read_attempt(run.path());
        assert_eq!(
            record.outcome,
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Expectation(ExpectationFailure {
                    matcher: crate::matchers::equality_matcher_id(),
                    polarity: crate::expectation::AssertionPolarity::Affirmed,
                    expected: "1001".to_owned(),
                    received: "1000".to_owned(),
                }),
                location: PanicLocation::At {
                    position: SourcePosition {
                        file: file!().into(),
                        line: expectation_line,
                        column: 37,
                    },
                    call_site: StepCallSite::InStep,
                },
            }))
        );
        assert_eq!(
            serde_json::to_value(&record.outcome)
                .expect("The outcome is JSON")
                .get("message"),
            Some(&serde_json::json!({
                "kind": "expectation",
                "matcher": "to_equal",
                "expected": "1001",
                "received": "1000",
            }))
        );
    }

    #[test]
    fn a_failed_expectation_keeps_each_values_pretty_debug_text() {
        use super::{AttemptOutcome, PanicMessage, RecordedStep, StepPhase, run_scenario_in};
        use crate::expectation::ExpectationFailure;

        #[derive(Debug, PartialEq)]
        struct Discount {
            cents: u32,
            currency: &'static str,
        }

        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
        let recording = ScenarioRecording::new(
            ScenarioCase::Single {
                behavior: "checkout.member_discount",
            },
            Some(run.path().to_owned()),
            AttemptNumber::Unnumbered,
        );
        let unwound = std::panic::catch_unwind(|| {
            run_scenario_in(recording, SOURCE, |steps| {
                const FIRST_LINE: u32 = line!() - 1;
                const LAST_LINE: u32 = FIRST_LINE + 18;
                steps.enter(
                    RecordedStep::primary(StepPhase::Then),
                    StepLines {
                        first: FIRST_LINE,
                        last: LAST_LINE,
                    },
                );
                crate::expect(Discount {
                    cents: 1000,
                    currency: "CAD",
                })
                .to_equal(Discount {
                    cents: 1001,
                    currency: "CAD",
                });
            })
        });
        assert!(unwound.is_err(), "The panic reaches the test harness");
        match read_attempt(run.path()).outcome {
            AttemptOutcome::Passed
            | AttemptOutcome::Skipped { .. }
            | AttemptOutcome::NotYetProven(_)
            | AttemptOutcome::UnexpectedPass(_)
            | AttemptOutcome::Failed { .. } => panic!("The differing discounts fail"),
            AttemptOutcome::Panicked(panic) => assert_eq!(
                panic.message,
                PanicMessage::Expectation(ExpectationFailure {
                    matcher: crate::matchers::equality_matcher_id(),
                    polarity: crate::expectation::AssertionPolarity::Affirmed,
                    expected: "Discount {\n    cents: 1001,\n    currency: \"CAD\",\n}".to_owned(),
                    received: "Discount {\n    cents: 1000,\n    currency: \"CAD\",\n}".to_owned(),
                })
            ),
        }
    }

    const HELPER_PANIC_LINE: u32 = line!() + 2;
    fn panic_in_a_helper() {
        panic!("The checkout helper panics");
    }

    #[cfg(not(target_env = "msvc"))]
    fn assert_helper_call_site(call_site: &crate::panic_location::StepCallSite, call_line: u32) {
        use crate::panic_location::{SourcePosition, StepCallSite};

        assert_eq!(
            call_site,
            &StepCallSite::Called(SourcePosition {
                file: file!().into(),
                line: call_line,
                column: 17,
            })
        );
    }

    #[cfg(target_env = "msvc")]
    fn assert_helper_call_site(call_site: &crate::panic_location::StepCallSite, call_line: u32) {
        use crate::panic_location::{CallSiteNotFound, FrameFact, FrameFile, StepCallSite};

        match call_site {
            StepCallSite::NotFound(CallSiteNotFound::NoMatchingFrame {
                scenario_file,
                step_lines,
                frames,
            }) => {
                assert_eq!(scenario_file.as_str(), SOURCE.file);
                assert_eq!(
                    step_lines,
                    &StepLines {
                        first: call_line - 11,
                        last: call_line + 1,
                    }
                );
                let (symbol, _) = frames
                    .iter()
                    .flat_map(|frame| &frame.symbols)
                    .filter_map(|symbol| match &symbol.file {
                        FrameFact::Known {
                            value: FrameFile::Utf8 { path },
                        } => Some((symbol, path)),
                        FrameFact::Known {
                            value: FrameFile::NonUtf8 { .. },
                        }
                        | FrameFact::NotReported => None,
                    })
                    .find(|(symbol, path)| {
                        path.as_std_path().ends_with(SOURCE.file)
                            && symbol.line == FrameFact::Known { value: call_line }
                    })
                    .expect("The helper's caller has a source file and line");
                assert_eq!(symbol.column, FrameFact::NotReported);
            }
            StepCallSite::InStep
            | StepCallSite::Called(_)
            | StepCallSite::NotFound(
                CallSiteNotFound::NotRecordedByRunner | CallSiteNotFound::StepNotEntered { .. },
            ) => {
                panic!("The dbghelp backend does not report source columns")
            }
        }
    }

    #[test]
    fn a_helper_panic_keeps_the_step_line_that_called_it() {
        use super::{
            AttemptOutcome, RecordedStep, ScenarioSource, StepLines, StepPhase, run_scenario_in,
        };
        use crate::panic_location::{PanicLocation, SourcePosition};

        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
        let recording = ScenarioRecording::new(
            ScenarioCase::Single {
                behavior: "checkout.member_discount",
            },
            Some(run.path().to_owned()),
            AttemptNumber::Unnumbered,
        );
        let mut call_line = 0;
        let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_scenario_in(recording, ScenarioSource { file: file!() }, |steps| {
                const FIRST_LINE: u32 = line!() - 1;
                const LAST_LINE: u32 = FIRST_LINE + 12;
                steps.enter(
                    RecordedStep::primary(StepPhase::Then),
                    StepLines {
                        first: FIRST_LINE,
                        last: LAST_LINE,
                    },
                );
                call_line = line!() + 1;
                panic_in_a_helper();
            })
        }));
        assert!(unwound.is_err(), "The panic reaches the test harness");
        match read_attempt(run.path()).outcome {
            AttemptOutcome::Passed
            | AttemptOutcome::Skipped { .. }
            | AttemptOutcome::NotYetProven(_)
            | AttemptOutcome::UnexpectedPass(_)
            | AttemptOutcome::Failed { .. } => panic!("The helper panics"),
            AttemptOutcome::Panicked(panic) => match panic.location {
                PanicLocation::At {
                    position,
                    call_site,
                } => {
                    assert_eq!(
                        position,
                        SourcePosition {
                            file: file!().into(),
                            line: HELPER_PANIC_LINE,
                            column: 9,
                        }
                    );
                    assert_helper_call_site(&call_site, call_line);
                }
                PanicLocation::Missing(reason) => {
                    panic!("The scenario panic is observed: {reason:?}")
                }
            },
        }
    }
}
