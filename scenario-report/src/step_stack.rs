//! The evidence for each step in a case, in run order.

use std::cmp::Ordering;
use std::convert::Infallible;
use std::fmt;

use given_when_then::scenario_catalog::{AddressedStep, ScenarioSteps, StepLabel, UnresolvedStep};
use given_when_then::scenario_run::{
    AttemptOutcome, ExpectedFailure, NativeFailure, NativeStepTrace, Panic, PanicStep,
    RecordedStep, RecordedStepPosition, ScenarioProgress, StepAddress, UnexpectedPass,
};

use super::attempt_records::SavedAttempt;
use super::code_frame::FramedPosition;
use super::run_report::{
    AttemptPrints, AttemptRow, CaseFailure, CaseStatus, FlakyAttemptEvidence, IncompleteReason,
};
use super::test_selection::Exclusion;

pub(super) enum StackEntry<'report> {
    Declared(StackStep<'report>),
    Panicked {
        heading: PanicHeading<'report>,
        panic: &'report Panic<FramedPosition>,
        output: AttemptPrints<'report>,
    },
}

pub(super) struct CaseSteps<'report> {
    pub(super) entries: Vec<StackEntry<'report>>,
    pub(super) unplaced: Option<UnplacedEvidence<'report>>,
}

pub(super) enum UnplacedEvidence<'report> {
    Attempt {
        step: UnresolvedStep,
        attempt: AttemptRow<'report>,
    },
    Progress(UnresolvedStep),
    Interruption {
        step: UnresolvedStep,
        trace: &'report NativeStepTrace<FramedPosition>,
    },
}

pub(super) enum PanicHeading<'report> {
    BeforeGiven,
    Declared {
        label: StackHeading,
        sentence: &'report str,
    },
}

/// The declared label and sentence of a step and what happened when it ran.
pub(super) struct StackStep<'report> {
    pub(super) label: StackHeading,
    pub(super) sentence: &'report str,
    pub(super) state: StepState<'report>,
}

pub(super) enum StackHeading {
    Declared(StepLabel),
    Failed(RecordedStep),
}

impl fmt::Display for StackHeading {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declared(label) => label.fmt(formatter),
            Self::Failed(step) => match step.position {
                RecordedStepPosition::Primary => step.label().fmt(formatter),
                RecordedStepPosition::Additional { ordinal, .. } => {
                    write!(formatter, "{} {ordinal}:", step.label())
                }
            },
        }
    }
}

/// What the case's outcome says happened at one step.
#[derive(Clone, Copy, Debug)]
pub(super) enum StepState<'report> {
    Passed,
    NativeFailure {
        declaration: &'report FramedPosition,
        trace: &'report NativeStepTrace<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    Interrupted {
        trace: &'report NativeStepTrace<FramedPosition>,
    },
    /// A `.failing()` comparison in `Then` passed unexpectedly.
    UnexpectedPass {
        unexpected_pass: &'report UnexpectedPass<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    /// A `.failing()` comparison in `Then` mismatched as expected.
    NotYetProven {
        expected_failure: &'report ExpectedFailure<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    /// An earlier step panicked, so this one did not run.
    NotReached,
    /// The runner's selection left the case out.
    NotRun,
    Skipped,
    /// The run cannot say whether the case passed.
    NoResult,
    Unverified,
}

/// Every step of a failed case in run order: steps before `panic.step` passed, `panic.step`
/// failed with its panic and output, and later steps were not reached.
fn failed_case_stack<'report>(
    steps: &'report ScenarioSteps,
    panic: &'report Panic<FramedPosition>,
    output: AttemptPrints<'report>,
) -> Result<Vec<StackEntry<'report>>, UnresolvedStep> {
    match panic.step {
        PanicStep::BeforeGiven => {
            let mut entries = vec![StackEntry::Panicked {
                heading: PanicHeading::BeforeGiven,
                panic,
                output,
            }];
            entries.extend(stack(steps, |_| StepState::NotReached));
            Ok(entries)
        }
        PanicStep::InStep(failed) => {
            let failed = steps.resolve_recorded_step(failed)?;
            Ok(steps
                .ordered()
                .map(
                    |step| match step.recorded.address().cmp(&failed.recorded.address()) {
                        Ordering::Less => declared_step(&step, StepState::Passed),
                        Ordering::Equal => StackEntry::Panicked {
                            heading: PanicHeading::Declared {
                                label: StackHeading::Failed(failed.recorded),
                                sentence: failed.content,
                            },
                            panic,
                            output,
                        },
                        Ordering::Greater => declared_step(&step, StepState::NotReached),
                    },
                )
                .collect())
        }
    }
}

fn native_failure_stack<'report>(
    steps: &'report ScenarioSteps,
    failure: &'report NativeFailure<FramedPosition>,
    output: AttemptPrints<'report>,
) -> Result<Vec<StackEntry<'report>>, UnresolvedStep> {
    match failure {
        NativeFailure::StepFailed {
            step,
            declaration,
            trace,
            ..
        } => {
            let failed = steps.resolve_step(*step)?;
            Ok(stack(steps, |current| {
                match current.cmp(&failed.recorded.address()) {
                    Ordering::Less => StepState::Passed,
                    Ordering::Equal => StepState::NativeFailure {
                        declaration,
                        trace,
                        output,
                    },
                    Ordering::Greater => StepState::NotReached,
                }
            }))
        }
        NativeFailure::UnknownStep { progress, .. } => progress_stack(steps, *progress),
    }
}

fn progress_stack(
    steps: &ScenarioSteps,
    progress: ScenarioProgress,
) -> Result<Vec<StackEntry<'_>>, UnresolvedStep> {
    match progress {
        ScenarioProgress::BeforeStep { step: next } | ScenarioProgress::InStep { step: next } => {
            let next = steps.resolve_step(next)?;
            Ok(stack(steps, |step| {
                match step.cmp(&next.recorded.address()) {
                    Ordering::Less => StepState::Passed,
                    Ordering::Equal | Ordering::Greater => StepState::NoResult,
                }
            }))
        }
        ScenarioProgress::SkippedStep { step: skipped } => {
            let skipped = steps.resolve_step(skipped)?;
            Ok(stack(steps, |step| {
                match step.cmp(&skipped.recorded.address()) {
                    Ordering::Less => StepState::Passed,
                    Ordering::Equal => StepState::Skipped,
                    Ordering::Greater => StepState::NotReached,
                }
            }))
        }
        ScenarioProgress::AllStepsPassed => Ok(stack(steps, |_| StepState::Passed)),
    }
}

fn interrupted_case_stack<'report>(
    steps: &'report ScenarioSteps,
    recorded: RecordedStep,
    trace: &'report NativeStepTrace<FramedPosition>,
) -> Result<Vec<StackEntry<'report>>, UnplacedEvidence<'report>> {
    let interrupted = steps
        .resolve_recorded_step(recorded)
        .map_err(|step| UnplacedEvidence::Interruption { step, trace })?;
    Ok(stack(steps, |current| {
        match current.cmp(&interrupted.recorded.address()) {
            Ordering::Less => StepState::Passed,
            Ordering::Equal => StepState::Interrupted { trace },
            Ordering::Greater => StepState::NoResult,
        }
    }))
}

/// Every step of a case whose `.failing()` assertion in `Then` passed unexpectedly.
fn unexpected_pass_stack<'report>(
    steps: &'report ScenarioSteps,
    unexpected_pass: &'report UnexpectedPass<FramedPosition>,
    output: AttemptPrints<'report>,
) -> Result<Vec<StackEntry<'report>>, UnresolvedStep> {
    marked_comparison_stack(
        steps,
        RecordedStep::then(unexpected_pass.step),
        StepState::UnexpectedPass {
            unexpected_pass,
            output,
        },
    )
}

fn expected_failure_stack<'report>(
    steps: &'report ScenarioSteps,
    expected_failure: &'report ExpectedFailure<FramedPosition>,
    output: AttemptPrints<'report>,
) -> Result<Vec<StackEntry<'report>>, UnresolvedStep> {
    marked_comparison_stack(
        steps,
        RecordedStep::then(expected_failure.step),
        StepState::NotYetProven {
            expected_failure,
            output,
        },
    )
}

/// Every step of the case in run order. In a failed case the steps before the panic passed,
/// the panic's step failed and the later steps were not reached.
#[must_use]
pub(super) fn case_stack<'report>(
    steps: &'report ScenarioSteps,
    status: &CaseStatus<'report, Infallible>,
) -> CaseSteps<'report> {
    match observed_case_stack(steps, status) {
        Ok(entries) => CaseSteps {
            entries,
            unplaced: None,
        },
        Err(unplaced) => CaseSteps {
            entries: stack(steps, |_| StepState::Unverified),
            unplaced: Some(unplaced),
        },
    }
}

fn observed_case_stack<'report>(
    steps: &'report ScenarioSteps,
    status: &CaseStatus<'report, Infallible>,
) -> Result<Vec<StackEntry<'report>>, UnplacedEvidence<'report>> {
    match status {
        CaseStatus::Failed {
            failure:
                CaseFailure::Panicked {
                    attempt, output, ..
                }
                | CaseFailure::Native {
                    attempt, output, ..
                },
        }
        | CaseStatus::UnexpectedPass {
            attempt, output, ..
        }
        | CaseStatus::NotYetProven {
            attempt, output, ..
        } => attempt_stack(steps, attempt, *output),
        CaseStatus::Failed {
            failure:
                CaseFailure::RejectedFlaky {
                    evidence: FlakyAttemptEvidence::Ordered { attempts },
                    ..
                },
        } => {
            let attempt = attempts.latest();
            attempt_stack(steps, attempt.saved, attempt.output)
        }
        CaseStatus::Failed {
            failure:
                CaseFailure::RejectedFlaky {
                    evidence: FlakyAttemptEvidence::Unverified { .. },
                    ..
                },
        } => Ok(stack(steps, |_| StepState::NoResult)),
        CaseStatus::Passed(_) => Ok(stack(steps, |_| StepState::Passed)),
        CaseStatus::NotRun { exclusion } => match exclusion {
            Exclusion::GoSkip { progress } => {
                progress_stack(steps, *progress).map_err(UnplacedEvidence::Progress)
            }
            Exclusion::GoParentSkip
            | Exclusion::AuthoredSkip
            | Exclusion::GoCaseSelection
            | Exclusion::SourceSelection
            | Exclusion::NameFilter
            | Exclusion::Ignored
            | Exclusion::FilterExpression
            | Exclusion::ScenarioFilter
            | Exclusion::DefaultFilter
            | Exclusion::Partition
            | Exclusion::AlreadyPassed
            | Exclusion::NotBenchmark
            | Exclusion::ListOnly
            | Exclusion::HelpOnly => Ok(stack(steps, |_| StepState::NotRun)),
        },
        CaseStatus::Incomplete { reason } => match reason {
            IncompleteReason::NativeTestInterrupted { step, trace, .. } => {
                interrupted_case_stack(steps, *step, trace)
            }
            IncompleteReason::NativeTestUnfinished { progress }
            | IncompleteReason::GoRetrySkipped { progress }
            | IncompleteReason::NativePassWithoutCompletedSteps { progress } => {
                progress_stack(steps, *progress).map_err(UnplacedEvidence::Progress)
            }
            IncompleteReason::NativeTestNotStarted
            | IncompleteReason::ModuleLoadFailed { .. }
            | IncompleteReason::GoPackageCouldNotStart { .. }
            | IncompleteReason::GleamRetryMissing { .. }
            | IncompleteReason::OdinRetryMissing { .. }
            | IncompleteReason::NativeTestUnbound { .. }
            | IncompleteReason::MissingResult
            | IncompleteReason::MissingTestSelection
            | IncompleteReason::UnreadableResults
            | IncompleteReason::ResultForExcludedTest { .. }
            | IncompleteReason::AttemptOrder { .. } => Ok(stack(steps, |_| StepState::NoResult)),
        },
        CaseStatus::ToDo(impossible) => match *impossible {},
    }
}

fn attempt_stack<'report>(
    steps: &'report ScenarioSteps,
    saved: &'report SavedAttempt,
    output: AttemptPrints<'report>,
) -> Result<Vec<StackEntry<'report>>, UnplacedEvidence<'report>> {
    let entries = match &saved.record.outcome {
        AttemptOutcome::Passed => Ok(stack(steps, |_| StepState::Passed)),
        AttemptOutcome::Skipped { .. } => Ok(stack(steps, |_| StepState::NotRun)),
        AttemptOutcome::Panicked(panic) => failed_case_stack(steps, panic, output),
        AttemptOutcome::Failed { failure } => native_failure_stack(steps, failure, output),
        AttemptOutcome::UnexpectedPass(unexpected_pass) => {
            unexpected_pass_stack(steps, unexpected_pass, output)
        }
        AttemptOutcome::NotYetProven(expected_failure) => {
            expected_failure_stack(steps, expected_failure, output)
        }
    };
    entries.map_err(|step| UnplacedEvidence::Attempt {
        step,
        attempt: AttemptRow {
            saved,
            output: Some(output),
        },
    })
}

fn marked_comparison_stack<'report>(
    steps: &'report ScenarioSteps,
    marked: RecordedStep,
    state: StepState<'report>,
) -> Result<Vec<StackEntry<'report>>, UnresolvedStep> {
    let marked = steps.resolve_recorded_step(marked)?;
    Ok(stack(steps, |step| {
        match step.cmp(&marked.recorded.address()) {
            Ordering::Less | Ordering::Greater => StepState::Passed,
            Ordering::Equal => state,
        }
    }))
}

fn stack<'report>(
    steps: &'report ScenarioSteps,
    state: impl Fn(StepAddress) -> StepState<'report>,
) -> Vec<StackEntry<'report>> {
    steps
        .ordered()
        .map(|step| {
            let disposition = state(step.recorded.address());
            declared_step(&step, disposition)
        })
        .collect()
}

fn declared_step<'report>(
    step: &AddressedStep<'report, String>,
    state: StepState<'report>,
) -> StackEntry<'report> {
    let label = match state {
        StepState::NativeFailure { .. } | StepState::UnexpectedPass { .. } => {
            StackHeading::Failed(step.recorded)
        }
        StepState::Passed
        | StepState::Interrupted { .. }
        | StepState::NotYetProven { .. }
        | StepState::NotReached
        | StepState::NotRun
        | StepState::Skipped
        | StepState::NoResult
        | StepState::Unverified => StackHeading::Declared(step.recorded.label()),
    };
    StackEntry::Declared(StackStep {
        label,
        sentence: step.content,
        state,
    })
}
