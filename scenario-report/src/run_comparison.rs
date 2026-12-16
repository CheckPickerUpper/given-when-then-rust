//! The declarations and outcomes recorded by two saved runs.

use std::borrow::Cow;
use std::collections::{HashMap, hash_map::Entry};
use std::fmt;
use std::io::Write;

use given_when_then::expectation::{
    ExpectationFailure, RefusedExpectation, UnexpectedPassAssertion,
};
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{
    AddressedStep, ScenarioRun, ScenarioSteps, UnresolvedStep,
};
use given_when_then::scenario_run::{
    ExpectedFailureReason, InterruptedStepTrace, NativeAssertion, NativeFailure, PanicMessage,
    PanicStep, RecordedStep, ScenarioCase, StepAddress,
};
use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use super::code_frame::FramedPosition;
use super::report_text::{incomplete_reason_text, native_failure_reason, not_run_note};
use super::rerun_command::SavedCaseLocation;
use super::run_facts::{RunFacts, RunnerExit};
use super::run_report::{
    AttemptPrints, CaseFailure, CaseOutcome, CaseOutputEvidence, CasePass, CaseSection, CaseStatus,
    IncompleteReason, LocatedCase, LocatedCaseKind, ReportCase, RunReport, StatusKind, WrittenCase,
    case_steps, located_identity,
};
use super::test_output::TestOutput;

/// The portable parts of two saved runs, paired by behavior ID and example key.
#[derive(Debug, Serialize)]
pub struct RunComparison<'report> {
    schema_version: u64,
    pub(super) previous: ComparedRun<'report>,
    pub(super) current: ComparedRun<'report>,
    pub(super) cases: Vec<ComparedCase<'report>>,
}

#[derive(Debug, Serialize)]
pub(super) struct ComparedRun<'report> {
    pub(super) id: &'report str,
    pub(super) started_at: Timestamp,
    pub(super) exit: &'report RunnerExit,
}

impl<'report> From<&'report RunFacts> for ComparedRun<'report> {
    fn from(run: &'report RunFacts) -> Self {
        Self {
            id: &run.id,
            started_at: run.started_at,
            exit: &run.exit,
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct ComparedCase<'report> {
    pub(super) identity: ScenarioCase<&'report str>,
    #[serde(flatten)]
    pub(super) presence: CasePresence<'report>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "presence", rename_all = "snake_case")]
pub(super) enum CasePresence<'report> {
    Matched(Box<MatchedCase<'report>>),
    Added { current: RecordedCase<'report> },
    Removed { previous: RecordedCase<'report> },
}

#[derive(Debug, Serialize)]
pub(super) struct MatchedCase<'report> {
    pub(super) previous: RecordedCase<'report>,
    pub(super) current: RecordedCase<'report>,
    pub(super) status_change: StatusChange,
    pub(super) declaration_change: DeclarationChange,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StatusChange {
    Regression,
    NewlyVerified,
    Changed,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DeclarationChange {
    Changed,
    Unchanged,
}

#[derive(Debug, Serialize)]
pub(super) struct RecordedCase<'report> {
    pub(super) declaration: CaseDeclaration<'report>,
    pub(super) status: StatusKind,
    #[serde(flatten)]
    pub(super) detail: OutcomeDetail<'report>,
    #[serde(flatten)]
    pub(super) native_evidence: ComparedNativeEvidence<'report>,
    #[serde(skip)]
    step_outcome: ComparedStepOutcome,
}

impl<'report> RecordedCase<'report> {
    pub(super) fn step_outcome(&self) -> ComparedStepOutcome {
        self.step_outcome
    }

    pub(super) fn native_diagnostic(&self) -> Option<&ComparedNativeEvidence<'report>> {
        if self.native_evidence.is_empty() {
            return None;
        }
        Some(&self.native_evidence)
    }

    pub(super) fn has_same_diagnostic(&self, other: &Self) -> bool {
        self.status == other.status
            && self.detail == other.detail
            && self.step_outcome == other.step_outcome
            && self.native_diagnostic() == other.native_diagnostic()
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct ComparedNativeEvidence<'report> {
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub(super) assertions: Cow<'report, [NativeAssertion<FramedPosition>]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) output: Option<&'report str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) trace: Option<&'report InterruptedStepTrace<FramedPosition>>,
}

impl ComparedNativeEvidence<'_> {
    pub(super) fn is_empty(&self) -> bool {
        self.assertions.is_empty() && self.output.is_none_or(str::is_empty) && self.trace.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ComparedStepOutcome {
    BeforeGiven,
    Failed(RecordedStep),
    Interrupted(RecordedStep),
    Marked(RecordedStep),
    Unresolved(UnresolvedStep),
    NoStepEvidence,
}

impl ComparedStepOutcome {
    pub(super) fn unresolved(self) -> Option<UnresolvedStep> {
        match self {
            Self::Unresolved(step) => Some(step),
            Self::BeforeGiven
            | Self::Failed(_)
            | Self::Interrupted(_)
            | Self::Marked(_)
            | Self::NoStepEvidence => None,
        }
    }
}

impl fmt::Display for ComparedStepOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeGiven => formatter.write_str("before Given"),
            Self::Failed(step) | Self::Interrupted(step) | Self::Marked(step) => {
                write!(formatter, "in {step}")
            }
            Self::Unresolved(_) | Self::NoStepEvidence => {
                formatter.write_str("at an unverified step")
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(super) enum OutcomeDetail<'report> {
    Matcher {
        expectation: MatcherEvidence<'report>,
    },
    Panic {
        panic_step: PanicStep,
    },
    StepFailure {
        failed_step: StepAddress,
        step_declaration: Option<&'report SourcePosition>,
    },
    Interrupted {
        interrupted_step: RecordedStep,
        reason: Cow<'report, str>,
    },
    Reason {
        reason: Cow<'report, str>,
    },
    NoDetail {},
}

impl OutcomeDetail<'_> {
    pub(super) fn is_visible(&self) -> bool {
        match self {
            Self::NoDetail {} => false,
            Self::Matcher { .. }
            | Self::Panic { .. }
            | Self::StepFailure { .. }
            | Self::Interrupted { .. }
            | Self::Reason { .. } => true,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum MatcherEvidence<'report> {
    Mismatch {
        step: PanicStep,
        #[serde(flatten)]
        comparison: &'report ExpectationFailure,
    },
    Refused {
        step: PanicStep,
        #[serde(flatten)]
        refusal: &'report RefusedExpectation,
    },
    ExpectedFailure {
        step: RecordedStep,
        #[serde(skip)]
        position: &'report FramedPosition,
        #[serde(flatten)]
        comparison: &'report ExpectationFailure,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<&'report ExpectedFailureReason>,
    },
    UnexpectedPass {
        step: RecordedStep,
        #[serde(skip)]
        position: &'report FramedPosition,
        #[serde(flatten)]
        assertion: &'report UnexpectedPassAssertion,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<&'report ExpectedFailureReason>,
    },
}

#[derive(Debug, Serialize)]
pub(super) struct CaseDeclaration<'report> {
    pub(super) feature: &'report str,
    pub(super) rule: Option<&'report str>,
    pub(super) scenario: &'report str,
    pub(super) body: CaseDeclarationBody<'report>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum CaseDeclarationBody<'report> {
    ToDo,
    Skipped {
        reason: &'report str,
        values: Option<&'report Value>,
    },
    Written {
        steps: &'report ScenarioSteps,
        skip_reason: Option<&'report str>,
        example: Option<ExampleDeclaration<'report>>,
    },
}

#[derive(Debug, Serialize)]
pub(super) struct ExampleDeclaration<'report> {
    pub(super) steps: &'report ScenarioSteps,
    pub(super) values: &'report Value,
}

/// Which input a refusal refers to.
#[derive(Clone, Copy, Debug, strum::Display)]
pub enum ComparisonSide {
    #[strum(serialize = "previous")]
    Previous,
    #[strum(serialize = "current")]
    Current,
}

/// Why a saved run's case cannot be paired unambiguously.
#[derive(Debug, Error)]
#[error(
    "The {side} report repeats case {identity:?} at entries {} and {}",
    .first, .second
)]
pub struct DuplicateComparisonCase {
    pub side: ComparisonSide,
    pub identity: ScenarioCase<String>,
    pub first: Box<ComparedEntry>,
    pub second: Box<ComparedEntry>,
}

/// Where one of the repeated cases occurs in the saved run's case order.
#[derive(Debug)]
pub struct ComparedEntry {
    pub number: usize,
    pub location: SavedCaseLocation,
}

impl fmt::Display for ComparedEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.number, self.location)
    }
}

/// Why a comparison could not be written as JSON.
#[derive(Debug, Error)]
#[error("Cannot write the comparison: {source}")]
pub struct ComparisonWriteRefusal {
    #[source]
    pub source: serde_json::Error,
}

/// Pairs the runs' catalog cases by identity in current report order, followed by removals
/// in previous report order.
///
/// # Errors
/// Refuses an identity occurring more than once in either saved run.
pub fn compare_run_reports<'report>(
    previous: &'report RunReport,
    current: &'report RunReport,
) -> Result<RunComparison<'report>, DuplicateComparisonCase> {
    let previous_cases = previous.located_cases();
    let current_cases = current.located_cases();
    let previous_index = index_cases(&previous_cases, ComparisonSide::Previous)?;
    let current_index = index_cases(&current_cases, ComparisonSide::Current)?;
    let mut cases: Vec<_> = current_cases
        .iter()
        .map(|located| {
            let identity = located_identity(located);
            let current = recorded_case(located);
            let presence = match previous_index.get(&identity) {
                Some(previous) => {
                    let previous = recorded_case(previous.located);
                    let status_change = compare_status(previous.status, current.status);
                    let declaration_change =
                        compare_declarations(&previous.declaration, &current.declaration);
                    CasePresence::Matched(Box::new(MatchedCase {
                        previous,
                        current,
                        status_change,
                        declaration_change,
                    }))
                }
                None => CasePresence::Added { current },
            };
            ComparedCase { identity, presence }
        })
        .collect();
    cases.extend(previous_cases.iter().filter_map(|located| {
        let identity = located_identity(located);
        if current_index.contains_key(&identity) {
            return None;
        }
        Some(ComparedCase {
            identity,
            presence: CasePresence::Removed {
                previous: recorded_case(located),
            },
        })
    }));
    Ok(RunComparison {
        schema_version: 2,
        previous: (&previous.run).into(),
        current: (&current.run).into(),
        cases,
    })
}

/// Writes the portable comparison JSON.
///
/// # Errors
/// Returns the serialization or destination write error.
pub fn write_run_comparison_json(
    comparison: &RunComparison<'_>,
    destination: impl Write,
) -> Result<(), ComparisonWriteRefusal> {
    serde_json::to_writer_pretty(destination, comparison)
        .map_err(|source| ComparisonWriteRefusal { source })
}

struct IndexedCase<'cases, 'report> {
    number: usize,
    located: &'cases LocatedCase<'report>,
}

impl From<&IndexedCase<'_, '_>> for ComparedEntry {
    fn from(entry: &IndexedCase<'_, '_>) -> Self {
        Self {
            number: entry.number,
            location: entry.located.place.into(),
        }
    }
}

fn index_cases<'cases, 'report>(
    cases: &'cases [LocatedCase<'report>],
    side: ComparisonSide,
) -> Result<
    HashMap<ScenarioCase<&'report str>, IndexedCase<'cases, 'report>>,
    DuplicateComparisonCase,
> {
    let mut indexed = HashMap::with_capacity(cases.len());
    for (index, located) in cases.iter().enumerate() {
        let identity = located_identity(located);
        let entry = IndexedCase {
            number: index + 1,
            located,
        };
        match indexed.entry(identity) {
            Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            Entry::Occupied(slot) => {
                return Err(DuplicateComparisonCase {
                    side,
                    identity: identity.into(),
                    first: Box::new(slot.get().into()),
                    second: Box::new((&entry).into()),
                });
            }
        }
    }
    Ok(indexed)
}

fn recorded_case<'report>(located: &LocatedCase<'report>) -> RecordedCase<'report> {
    let status = located.status();
    let (body, detail, native_evidence, step_outcome) = match located.case {
        LocatedCaseKind::ToDo => (
            CaseDeclarationBody::ToDo,
            OutcomeDetail::NoDetail {},
            ComparedNativeEvidence::default(),
            ComparedStepOutcome::NoStepEvidence,
        ),
        LocatedCaseKind::Skipped { reason, case } => {
            let values = match &case.declaration {
                super::run_report::SkippedCaseDeclaration::Single => None,
                super::run_report::SkippedCaseDeclaration::Example { values, .. } => Some(values),
            };
            let visible_reason = super::report_text::authored_skip_text(reason, case.exclusion);
            (
                CaseDeclarationBody::Skipped { reason, values },
                OutcomeDetail::Reason {
                    reason: Cow::Borrowed(visible_reason),
                },
                ComparedNativeEvidence::default(),
                ComparedStepOutcome::NoStepEvidence,
            )
        }
        LocatedCaseKind::Written { written, case } => {
            let concrete = case_steps(written, case);
            let example = match case {
                WrittenCase::Single { .. } => None,
                WrittenCase::Example { example } => Some(ExampleDeclaration {
                    steps: concrete,
                    values: &example.values,
                }),
            };
            let skip_reason = match &written.run {
                ScenarioRun::Runs => None,
                ScenarioRun::Skipped { reason } => Some(reason.as_str()),
            };
            let detail = outcome_detail(&status, &written.run);
            let step_outcome = resolve_outcome_step(concrete, &detail);
            (
                CaseDeclarationBody::Written {
                    steps: &written.steps,
                    skip_reason,
                    example,
                },
                detail,
                compared_native_evidence(case.report_case(), &status),
                step_outcome,
            )
        }
    };
    let rule = match located.place.section {
        CaseSection::Feature => None,
        CaseSection::Rule { name } => Some(name),
    };
    RecordedCase {
        declaration: CaseDeclaration {
            feature: located.place.feature,
            rule,
            scenario: &located.place.scenario.sentence,
            body,
        },
        status: StatusKind::from(&status),
        detail,
        native_evidence,
        step_outcome,
    }
}

fn resolve_outcome_step(steps: &ScenarioSteps, detail: &OutcomeDetail<'_>) -> ComparedStepOutcome {
    match detail {
        OutcomeDetail::Matcher {
            expectation:
                MatcherEvidence::Mismatch { step, .. } | MatcherEvidence::Refused { step, .. },
        }
        | OutcomeDetail::Panic { panic_step: step } => match step {
            PanicStep::BeforeGiven => ComparedStepOutcome::BeforeGiven,
            PanicStep::InStep(recorded) => compared_step_outcome(
                steps.resolve_recorded_step(*recorded),
                ComparedStepOutcome::Failed,
            ),
        },
        OutcomeDetail::StepFailure { failed_step, .. } => compared_step_outcome(
            steps
                .resolve_step(*failed_step)
                .map_err(UnresolvedStep::from),
            ComparedStepOutcome::Failed,
        ),
        OutcomeDetail::Interrupted {
            interrupted_step, ..
        } => compared_step_outcome(
            steps.resolve_recorded_step(*interrupted_step),
            ComparedStepOutcome::Interrupted,
        ),
        OutcomeDetail::Matcher {
            expectation:
                MatcherEvidence::ExpectedFailure { step, .. }
                | MatcherEvidence::UnexpectedPass { step, .. },
        } => compared_step_outcome(
            steps.resolve_recorded_step(*step),
            ComparedStepOutcome::Marked,
        ),
        OutcomeDetail::Reason { .. } | OutcomeDetail::NoDetail {} => {
            ComparedStepOutcome::NoStepEvidence
        }
    }
}

fn compared_step_outcome(
    resolution: Result<AddressedStep<'_, String>, UnresolvedStep>,
    found: fn(RecordedStep) -> ComparedStepOutcome,
) -> ComparedStepOutcome {
    match resolution {
        Ok(step) => found(step.recorded),
        Err(step) => ComparedStepOutcome::Unresolved(step),
    }
}

fn outcome_detail<'report>(
    status: &CaseStatus<'report, ()>,
    run: &'report ScenarioRun,
) -> OutcomeDetail<'report> {
    match status {
        CaseStatus::Failed {
            failure: CaseFailure::Panicked { panic, .. },
        } => match &panic.message {
            PanicMessage::Expectation(comparison) => OutcomeDetail::Matcher {
                expectation: MatcherEvidence::Mismatch {
                    step: panic.step,
                    comparison,
                },
            },
            PanicMessage::RefusedExpectation(refusal) => OutcomeDetail::Matcher {
                expectation: MatcherEvidence::Refused {
                    step: panic.step,
                    refusal,
                },
            },
            PanicMessage::Text { .. } | PanicMessage::NotText => OutcomeDetail::Panic {
                panic_step: panic.step,
            },
        },
        CaseStatus::NotYetProven {
            expected_failure, ..
        } => OutcomeDetail::Matcher {
            expectation: MatcherEvidence::ExpectedFailure {
                step: RecordedStep::then(expected_failure.step),
                position: &expected_failure.location.position,
                comparison: &expected_failure.failure,
                because: expected_failure.because.as_ref(),
            },
        },
        CaseStatus::UnexpectedPass {
            unexpected_pass, ..
        } => OutcomeDetail::Matcher {
            expectation: MatcherEvidence::UnexpectedPass {
                step: RecordedStep::then(unexpected_pass.step),
                position: &unexpected_pass.location.position,
                assertion: &unexpected_pass.assertion,
                because: unexpected_pass.because.as_ref(),
            },
        },
        CaseStatus::Failed {
            failure: CaseFailure::Native { failure, .. },
        } => match failure {
            NativeFailure::StepFailed {
                step, declaration, ..
            } => OutcomeDetail::StepFailure {
                failed_step: *step,
                step_declaration: declaration.point().map(|point| &point.position),
            },
            NativeFailure::UnknownStep { .. } => OutcomeDetail::Reason {
                reason: native_failure_reason(failure),
            },
        },
        CaseStatus::Failed {
            failure: CaseFailure::RejectedFlaky { .. },
        } => OutcomeDetail::Reason {
            reason: Cow::Borrowed("Passed on retry and rejected by nextest"),
        },
        CaseStatus::Incomplete {
            reason: IncompleteReason::AttemptOrder { .. },
        } => OutcomeDetail::Reason {
            reason: Cow::Borrowed("The final attempt could not be determined"),
        },
        CaseStatus::Incomplete {
            reason: reason @ IncompleteReason::NativeTestInterrupted { step, .. },
        } => OutcomeDetail::Interrupted {
            interrupted_step: *step,
            reason: Cow::Owned(incomplete_reason_text(reason)),
        },
        CaseStatus::Incomplete { reason } => OutcomeDetail::Reason {
            reason: Cow::Owned(incomplete_reason_text(reason)),
        },
        CaseStatus::NotRun { exclusion } => OutcomeDetail::Reason {
            reason: Cow::Borrowed(not_run_note(run, *exclusion)),
        },
        CaseStatus::Passed(CasePass::Recovered { failed_attempts }) => OutcomeDetail::Reason {
            reason: match failed_attempts.get() {
                1 => Cow::Borrowed("Failed once · passed on retry"),
                count => Cow::Owned(format!("Failed {count} times · passed on retry")),
            },
        },
        CaseStatus::Passed(CasePass::NoEarlierFailure) | CaseStatus::ToDo(()) => {
            OutcomeDetail::NoDetail {}
        }
    }
}

fn compared_native_evidence<'report>(
    case: &'report ReportCase,
    status: &CaseStatus<'report, ()>,
) -> ComparedNativeEvidence<'report> {
    let (failed_assertions, failed_output, trace) = match status {
        CaseStatus::Failed {
            failure: CaseFailure::Native {
                failure, output, ..
            },
        } => match failure {
            NativeFailure::StepFailed {
                assertions, trace, ..
            } => (
                assertions.as_slice(),
                merged_test_output(*output),
                trace.observed(),
            ),
            NativeFailure::UnknownStep { assertions, .. } if !assertions.is_empty() => {
                (assertions.as_slice(), merged_test_output(*output), None)
            }
            NativeFailure::UnknownStep { .. } => (&[][..], None, None),
        },
        CaseStatus::Incomplete {
            reason: IncompleteReason::NativeTestInterrupted { trace, .. },
        } => (&[][..], None, trace.observed()),
        CaseStatus::Failed {
            failure: CaseFailure::Panicked { .. } | CaseFailure::RejectedFlaky { .. },
        }
        | CaseStatus::Passed(_)
        | CaseStatus::Incomplete { .. }
        | CaseStatus::NotRun { .. }
        | CaseStatus::UnexpectedPass { .. }
        | CaseStatus::NotYetProven { .. }
        | CaseStatus::ToDo(()) => (&[][..], None, None),
    };
    let assertions = all_native_assertions(failed_assertions, &case.native_assertions);
    let output = if assertions.is_empty() && trace.is_none() {
        failed_output
    } else {
        failed_output.or_else(|| case_merged_output(&case.outcome))
    };
    ComparedNativeEvidence {
        assertions,
        output,
        trace,
    }
}

fn all_native_assertions<'report>(
    attempt: &'report [NativeAssertion<FramedPosition>],
    case: &'report [NativeAssertion<FramedPosition>],
) -> Cow<'report, [NativeAssertion<FramedPosition>]> {
    if attempt.is_empty() {
        return Cow::Borrowed(case);
    }
    if case.is_empty() || attempt == case {
        return Cow::Borrowed(attempt);
    }
    Cow::Owned(
        attempt
            .iter()
            .chain(case.iter().filter(|entry| !attempt.contains(entry)))
            .cloned()
            .collect(),
    )
}

fn case_merged_output(outcome: &CaseOutcome) -> Option<&str> {
    match outcome {
        CaseOutcome::Ran { attempts } => merged_test_output(attempts.latest().output),
        CaseOutcome::RejectedFlaky { .. }
        | CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::NativeSkipped { .. }
        | CaseOutcome::Incomplete { .. }
        | CaseOutcome::IncompleteRetry { .. } => match outcome.case_output_evidence()? {
            CaseOutputEvidence::Merged(text) => Some(text),
            CaseOutputEvidence::UnassignedJunit(_)
            | CaseOutputEvidence::IncompleteCaptureGap(_) => None,
        },
    }
}

fn merged_test_output(output: AttemptPrints<'_>) -> Option<&str> {
    match output {
        AttemptPrints::Assigned(TestOutput::Merged { text }) => Some(text),
        AttemptPrints::Assigned(
            TestOutput::Captured { .. }
            | TestOutput::OneStream { .. }
            | TestOutput::NotKept
            | TestOutput::NotCaptured { .. },
        )
        | AttemptPrints::Unassigned(_) => None,
    }
}

fn compare_status(previous: StatusKind, current: StatusKind) -> StatusChange {
    if previous == current {
        return StatusChange::Unchanged;
    }
    match (previous, current) {
        (
            StatusKind::Passed,
            StatusKind::Failed | StatusKind::UnexpectedPass | StatusKind::Incomplete,
        ) => StatusChange::Regression,
        (StatusKind::Failed | StatusKind::NotYetProven, StatusKind::Passed) => {
            StatusChange::NewlyVerified
        }
        (
            StatusKind::Passed,
            StatusKind::NotYetProven | StatusKind::Passed | StatusKind::NotRun | StatusKind::ToDo,
        )
        | (
            StatusKind::Failed | StatusKind::NotYetProven,
            StatusKind::Failed
            | StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotYetProven
            | StatusKind::NotRun
            | StatusKind::ToDo,
        )
        | (
            StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotRun
            | StatusKind::ToDo,
            StatusKind::Failed
            | StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotYetProven
            | StatusKind::Passed
            | StatusKind::NotRun
            | StatusKind::ToDo,
        ) => StatusChange::Changed,
    }
}

fn compare_declarations(
    previous: &CaseDeclaration<'_>,
    current: &CaseDeclaration<'_>,
) -> DeclarationChange {
    if previous.feature == current.feature
        && previous.rule == current.rule
        && previous.scenario == current.scenario
        && same_declaration_body(&previous.body, &current.body)
    {
        DeclarationChange::Unchanged
    } else {
        DeclarationChange::Changed
    }
}

fn same_declaration_body(
    previous: &CaseDeclarationBody<'_>,
    current: &CaseDeclarationBody<'_>,
) -> bool {
    match (previous, current) {
        (CaseDeclarationBody::ToDo, CaseDeclarationBody::ToDo) => true,
        (
            CaseDeclarationBody::Skipped {
                reason: previous_reason,
                values: previous_values,
            },
            CaseDeclarationBody::Skipped {
                reason: current_reason,
                values: current_values,
            },
        ) => previous_reason == current_reason && previous_values == current_values,
        (
            CaseDeclarationBody::Written {
                steps: previous_steps,
                skip_reason: previous_skip,
                example: previous_example,
            },
            CaseDeclarationBody::Written {
                steps: current_steps,
                skip_reason: current_skip,
                example: current_example,
            },
        ) => {
            previous_steps == current_steps
                && previous_skip == current_skip
                && same_example(previous_example.as_ref(), current_example.as_ref())
        }
        (CaseDeclarationBody::ToDo, CaseDeclarationBody::Written { .. })
        | (CaseDeclarationBody::Written { .. }, CaseDeclarationBody::ToDo)
        | (
            CaseDeclarationBody::Skipped { .. },
            CaseDeclarationBody::ToDo | CaseDeclarationBody::Written { .. },
        )
        | (
            CaseDeclarationBody::ToDo | CaseDeclarationBody::Written { .. },
            CaseDeclarationBody::Skipped { .. },
        ) => false,
    }
}

fn same_example(
    previous: Option<&ExampleDeclaration<'_>>,
    current: Option<&ExampleDeclaration<'_>>,
) -> bool {
    match (previous, current) {
        (None, None) => true,
        (Some(previous), Some(current)) => {
            previous.steps == current.steps && previous.values == current.values
        }
        (None, Some(_)) | (Some(_), None) => false,
    }
}
