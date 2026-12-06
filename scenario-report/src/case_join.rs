//! Join a catalog case to what an imported run recorded of it, the same way for every runner
//! whose saved files this library imports (Go's `gwt test` and roblox-ts's `oja-gwt test`): a
//! case the run left out is Not run, and a selected case with no end is Incomplete.

use given_when_then::scenario_run::{NativeStepTrace, RecordedStep, ScenarioProgress};

use crate::code_frame::FramedPosition;
use crate::run_report::{CaseOutcome, IncompleteOutput, IncompleteReason, InterruptionCause};
use crate::test_selection::Exclusion;

/// A catalog case joined to its run: left out, with what the run recorded of it, or selected.
pub(crate) enum CaseJoin<Record> {
    NotRun {
        exclusion: Exclusion,
        record: Record,
    },
    Selected(Record),
}

/// Whether a case's record shows that the case started.
pub(crate) enum RecordedStart {
    Started,
    NotStarted,
}

/// The run left a case out and still recorded it starting.
pub(crate) struct ExcludedCaseRan {
    pub(crate) exclusion: Exclusion,
}

/// Joins a case to its record: a case the run's selection, filters, module choice or skip left
/// out is Not run, and must not have started.
///
/// # Errors
///
/// Returns [`ExcludedCaseRan`] when the run left the case out and its record shows it started.
pub(crate) fn join_case<Record>(
    exclusion: Option<Exclusion>,
    record: Record,
    start: impl FnOnce(&Record) -> RecordedStart,
) -> Result<CaseJoin<Record>, ExcludedCaseRan> {
    let Some(exclusion) = exclusion else {
        return Ok(CaseJoin::Selected(record));
    };
    match start(&record) {
        RecordedStart::NotStarted => Ok(CaseJoin::NotRun { exclusion, record }),
        RecordedStart::Started => Err(ExcludedCaseRan { exclusion }),
    }
}

/// The step a runner stopped a case in, why, and the stack it was stopped with.
pub(crate) struct StepInterruption {
    pub(crate) step: RecordedStep,
    pub(crate) cause: InterruptionCause,
    pub(crate) trace: NativeStepTrace<FramedPosition>,
}

/// Why a selected case that started has no end: the runner stopped it in a step, or its record
/// stops at `progress`.
pub(crate) fn unfinished(
    progress: ScenarioProgress,
    interruption: Option<StepInterruption>,
) -> IncompleteReason {
    match interruption {
        Some(StepInterruption { step, cause, trace }) => {
            IncompleteReason::NativeTestInterrupted { step, cause, trace }
        }
        None => IncompleteReason::NativeTestUnfinished { progress },
    }
}

/// A selected case with no verified result and the output it printed.
pub(crate) fn incomplete(reason: IncompleteReason, text: String) -> CaseOutcome {
    CaseOutcome::Incomplete {
        reason,
        attempts: Vec::new(),
        output: IncompleteOutput::Merged { text },
    }
}
