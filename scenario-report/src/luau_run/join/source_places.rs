//! Place what Lune names by compiled Luau line in the TypeScript a reader wrote: a failed check,
//! the calls that led to it, and the frames of a thread the run interrupted.

use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

use camino::Utf8Path;
use given_when_then::panic_location::{SourcePosition, StepCallSite};
use given_when_then::scenario_run::{
    InterruptedStepFrame, InterruptedStepTrace, NativeAssertion, NativeStepTrace, RecordedStep,
};

use super::super::events::{
    LuauCaller, LuauCheck, LuauComparison, LuauFrame, LuauInterruptReason, LuauInterruption,
    LuauJudgedCheck, LuauStack,
};
use super::super::line_map::{CallName, LinePlace};
use super::{AttemptPrints, LuauReportJoin, LuauRunRefusal, expectation_failure};
use crate::case_join::StepInterruption;
use crate::code_frame::FramedPosition;
use crate::native_case_events::read_step_address;
use crate::run_report::InterruptionCause;

/// Which of a failed case's checks explain its failure: those of the step that failed, or all of
/// them when the run did not say which step failed.
#[derive(Clone, Copy)]
pub(super) enum CheckScope {
    Step(RecordedStep),
    Case,
}

/// The calls that led to a check, placed in TypeScript, and how many the host knew no file for.
pub(super) struct PlacedCallers {
    frames: Vec<FramedPosition>,
    omitted: usize,
}

/// A judged check's matcher call placed in TypeScript, and the calls that led to it.
pub(super) struct PlacedCheck {
    pub(super) position: FramedPosition,
    pub(super) callers: PlacedCallers,
}

/// Where the scenario step called the helper that made a check: the outermost placed call, or the
/// step itself when the step made the check.
pub(super) fn step_call_site(callers: &PlacedCallers) -> StepCallSite<FramedPosition> {
    match (callers.frames.last(), callers.omitted) {
        (Some(step_call), _) => StepCallSite::Called(step_call.clone()),
        (None, 0) => StepCallSite::InStep,
        (None, _) => StepCallSite::not_recorded(),
    }
}

/// The calls that led to a check made inside a helper: the matcher call first, then each caller
/// out to the step. A check the step made itself has no trace.
fn caller_trace(
    comparison: &LuauComparison,
    position: FramedPosition,
    callers: &PlacedCallers,
) -> NativeStepTrace<FramedPosition> {
    if callers.frames.is_empty() && callers.omitted == 0 {
        return NativeStepTrace::NotRecorded;
    }
    NativeStepTrace::Observed(Box::new(InterruptedStepTrace::Retained {
        first: InterruptedStepFrame {
            function: comparison.matcher.method.clone(),
            location: position,
        },
        callers: callers
            .frames
            .iter()
            .map(|location| InterruptedStepFrame {
                function: String::new(),
                location: location.clone(),
            })
            .collect(),
        omitted_frames: NonZeroUsize::new(callers.omitted),
    }))
}

/// A failed attempt's checks and the calls that led to the last one.
pub(super) struct FailedChecks {
    pub(super) assertions: Vec<NativeAssertion<FramedPosition>>,
    pub(super) trace: NativeStepTrace<FramedPosition>,
}

impl LuauReportJoin<'_> {
    /// The failed checks the report shows for a failure in `scope`, each placed at its TypeScript
    /// matcher call, and the calls that led to the last of them.
    pub(super) fn failed_checks(
        &self,
        address: &str,
        checks: Vec<LuauCheck>,
        scope: CheckScope,
        prints: &mut AttemptPrints,
    ) -> Result<FailedChecks, LuauRunRefusal> {
        let mut failed = FailedChecks {
            assertions: Vec::new(),
            trace: NativeStepTrace::NotRecorded,
        };
        for check in checks {
            match scope {
                CheckScope::Case => {}
                CheckScope::Step(step) => {
                    let recorded =
                        read_step_address(&check.step, &check.step).map_err(|source| {
                            LuauRunRefusal::CheckStep {
                                path: self.path.to_owned(),
                                case: address.to_owned(),
                                line: check.event_line,
                                source: Box::new(source),
                            }
                        })?;
                    // A check that failed in an earlier step whose code caught its error did not
                    // stop the case; only the failed step's checks explain the failure.
                    if recorded != step {
                        continue;
                    }
                }
            }
            let comparison = check.check.comparison.clone();
            // A check made from a chunk the host knows no project file for has no place; its
            // error is already in the case's output.
            let Some(placed) = self.placed_check(check.check, prints) else {
                continue;
            };
            failed.trace = caller_trace(&comparison, placed.position.clone(), &placed.callers);
            failed.assertions.push(NativeAssertion::Mismatch {
                comparison: expectation_failure(comparison),
                position: placed.position,
                call_site: step_call_site(&placed.callers),
            });
        }
        Ok(failed)
    }

    /// A judged check's matcher call and the calls that led to it, placed in TypeScript, or
    /// nothing when the host knew no project file for the matcher's chunk.
    pub(super) fn placed_check(
        &self,
        check: LuauJudgedCheck,
        prints: &mut AttemptPrints,
    ) -> Option<PlacedCheck> {
        let file = check.file?;
        let call = CallName::Named(check.comparison.matcher.method);
        let position = self.framed(self.placed(&file, check.line, call, prints));
        Some(PlacedCheck {
            position,
            callers: self.placed_callers(check.callers, prints),
        })
    }

    /// Each call that led to a check made inside a helper, innermost first, placed in
    /// TypeScript; the last is the call in the scenario step.
    pub(super) fn placed_callers(
        &self,
        callers: Vec<LuauCaller>,
        prints: &mut AttemptPrints,
    ) -> PlacedCallers {
        let mut placed = PlacedCallers {
            frames: Vec::new(),
            omitted: 0,
        };
        for caller in callers {
            match caller.file {
                Some(file) => placed.frames.push(self.framed(self.placed(
                    &file,
                    caller.line,
                    CallName::First,
                    prints,
                ))),
                None => placed.omitted += 1,
            }
        }
        placed
    }

    /// The TypeScript position of `call` on a compiled line, or the compiled line itself with a
    /// note in the attempt's output saying why.
    fn placed(
        &self,
        file: &Utf8Path,
        line: NonZeroU32,
        call: CallName,
        prints: &mut AttemptPrints,
    ) -> SourcePosition {
        match self.line_map.place(file, line, call) {
            LinePlace::Source(position) => position,
            LinePlace::Compiled { position, gap } => {
                prints.note(&gap.sentence(file, line));
                position
            }
        }
    }

    /// The step the run stopped a case in, why, and the frames of its thread placed in
    /// TypeScript; nothing for a case stopped before its first step.
    pub(super) fn step_interruption(
        &self,
        address: &str,
        interruption: LuauInterruption,
        prints: &mut AttemptPrints,
    ) -> Result<Option<StepInterruption>, LuauRunRefusal> {
        let LuauInterruption {
            step,
            line,
            reason,
            stack,
        } = interruption;
        let Some(step) = step else {
            return Ok(None);
        };
        let step =
            step.parse::<RecordedStep>()
                .map_err(|source| LuauRunRefusal::InterruptedStep {
                    path: self.path.to_owned(),
                    case: address.to_owned(),
                    line,
                    source: Box::new(source),
                })?;
        let limit = match reason {
            LuauInterruptReason::TimedOut { seconds } => {
                Duration::from_secs(u64::from(seconds.get()))
            }
        };
        let (cause, trace) = match stack {
            LuauStack::NeverYielded { grace_seconds } => (
                InterruptionCause::TimedOutWithoutYield {
                    limit,
                    grace: Duration::from_secs(u64::from(grace_seconds.get())),
                },
                NativeStepTrace::NotRecorded,
            ),
            LuauStack::NoLuauFrames => (
                InterruptionCause::TimedOut { limit },
                NativeStepTrace::NotRecorded,
            ),
            LuauStack::Read {
                frames,
                omitted_frames,
            } => (
                InterruptionCause::TimedOut { limit },
                self.stack_trace(frames, omitted_frames, prints),
            ),
        };
        Ok(Some(StepInterruption { step, cause, trace }))
    }

    fn stack_trace(
        &self,
        frames: Vec<LuauFrame>,
        omitted_frames: usize,
        prints: &mut AttemptPrints,
    ) -> NativeStepTrace<FramedPosition> {
        let mut unplaced = omitted_frames;
        let mut placed = Vec::new();
        for frame in frames {
            match frame.file {
                Some(file) => placed.push(InterruptedStepFrame {
                    function: frame.function,
                    location: self.framed(self.placed(&file, frame.line, CallName::First, prints)),
                }),
                None => unplaced += 1,
            }
        }
        let omitted_frames = NonZeroUsize::new(unplaced);
        let mut placed = placed.into_iter();
        match (placed.next(), omitted_frames) {
            (Some(first), omitted_frames) => {
                NativeStepTrace::Observed(Box::new(InterruptedStepTrace::Retained {
                    first,
                    callers: placed.collect(),
                    omitted_frames,
                }))
            }
            (None, Some(omitted_frames)) => {
                NativeStepTrace::Observed(Box::new(InterruptedStepTrace::FullyOmitted {
                    omitted_frames,
                }))
            }
            (None, None) => NativeStepTrace::NotRecorded,
        }
    }
}
