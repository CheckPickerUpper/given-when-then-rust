//! Bind Go's interruption attribute to the callback that recorded it.

use std::num::NonZeroUsize;

use camino::Utf8Path;
use given_when_then::scenario_run::{InterruptedStepFrame, InterruptedStepTrace, RecordedStep};
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use super::code_frame::{FramedPosition, GoLocation, frame_go_position};
use super::go_case_evidence::{GoEventRefusal, GoVerdict};
use super::native_case_events::{
    CaseEnd, CaseTerminal, StepEvidence, UnfinishedStep, read_step_address,
};

pub(super) const INTERRUPTED_STEP_ATTRIBUTE: &str = "given_when_then.interrupted_step";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InterruptedStepAttribute {
    step: String,
    frames: Vec<InterruptedStepFrame<GoLocation>>,
    #[serde(default, deserialize_with = "omitted_frames")]
    omitted_frames: Option<NonZeroUsize>,
}

fn omitted_frames<'de, Input: Deserializer<'de>>(
    input: Input,
) -> Result<Option<NonZeroUsize>, Input::Error> {
    NonZeroUsize::deserialize(input).map(Some)
}

/// Why the stream cannot establish an interrupted callback.
#[derive(Debug, Error)]
pub enum GoInterruptionRefusal {
    #[error("Invalid interrupted step attribute {value:?}: {source}")]
    Decode {
        value: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("Interrupted step {step} on line {line} has no stack frames or omitted frame count")]
    EmptyTrace { step: RecordedStep, line: usize },
    #[error("The interrupted step attribute is outside a declared Go case")]
    OutsideCase,
    #[error(
        "Interrupted step {step} on line {line} repeated the interruption in {first_step} on line {first_line}"
    )]
    Repeated {
        step: RecordedStep,
        line: usize,
        first_step: RecordedStep,
        first_line: usize,
    },
    #[error(
        "Interrupted step {step} on line {line} disagrees with the observed step {observed} on line {observed_line}"
    )]
    WrongStep {
        step: RecordedStep,
        line: usize,
        observed: RecordedStep,
        observed_line: usize,
    },
    #[error("Interrupted step {step} on line {line} disagrees with the step trace: {observed}")]
    StepNotEntered {
        step: RecordedStep,
        line: usize,
        observed: UnfinishedStep,
    },
    #[error(
        "Interrupted step {step} on line {line} has no failed callback outcome. {observed}. Go reported fail on line {terminal_line}"
    )]
    MissingFailure {
        step: RecordedStep,
        line: usize,
        observed: UnfinishedStep,
        terminal_line: usize,
    },
    #[error("Interrupted step {step} on line {line} disagrees with the successful steps")]
    BodyPassed { step: RecordedStep, line: usize },
    #[error(
        "Interrupted step {step} on line {line} conflicts with native {action} on line {terminal_line}"
    )]
    ConflictingTerminal {
        step: RecordedStep,
        line: usize,
        action: &'static str,
        terminal_line: usize,
    },
}

pub(super) struct ObservedGoInterruption {
    pub(super) step: RecordedStep,
    pub(super) line: usize,
    trace: InterruptedStepTrace<GoLocation>,
}

pub(super) struct BoundGoInterruption {
    pub(super) step: RecordedStep,
    pub(super) trace: Box<InterruptedStepTrace<FramedPosition>>,
}

#[derive(Clone, Copy)]
pub(super) enum GoInterruptionEnd<'event> {
    Unfinished {
        run_line: usize,
    },
    Finished {
        terminal: &'event CaseTerminal<GoVerdict>,
        line: usize,
    },
}

impl ObservedGoInterruption {
    pub(super) fn read(value: &str, line: usize) -> Result<Self, GoEventRefusal> {
        let InterruptedStepAttribute {
            step,
            frames,
            omitted_frames,
        } = serde_json::from_str(value).map_err(|source| {
            GoEventRefusal::Interruption(Box::new(GoInterruptionRefusal::Decode {
                value: value.to_owned(),
                source,
            }))
        })?;
        let step = read_step_address(&step, &step)?;
        let mut frames = frames.into_iter();
        let trace = match (frames.next(), omitted_frames) {
            (Some(first), omitted_frames) => InterruptedStepTrace::Retained {
                first,
                callers: frames.collect(),
                omitted_frames,
            },
            (None, Some(omitted_frames)) => InterruptedStepTrace::FullyOmitted { omitted_frames },
            (None, None) => {
                return Err(GoEventRefusal::Interruption(Box::new(
                    GoInterruptionRefusal::EmptyTrace { step, line },
                )));
            }
        };
        Ok(Self { step, line, trace })
    }

    pub(super) fn bind(
        self,
        evidence: &StepEvidence<'_>,
        end: GoInterruptionEnd<'_>,
        package: &str,
        directory: Option<&Utf8Path>,
    ) -> Result<BoundGoInterruption, GoInterruptionRefusal> {
        let fail_line = match end {
            GoInterruptionEnd::Unfinished { .. } => None,
            GoInterruptionEnd::Finished {
                terminal:
                    CaseTerminal::Result(CaseEnd {
                        result: GoVerdict::Fail,
                        ..
                    }),
                line,
            } => Some(line),
            GoInterruptionEnd::Finished { terminal, line } => {
                return Err(GoInterruptionRefusal::ConflictingTerminal {
                    step: self.step,
                    line: self.line,
                    action: terminal.action(),
                    terminal_line: line,
                });
            }
        };
        let (observed, observed_line) = match (evidence, fail_line) {
            (StepEvidence::Failed { declaration, line }, _) => (declaration.recorded, *line),
            (StepEvidence::Unfinished(UnfinishedStep::Entered { step, line }), None) => {
                (*step, *line)
            }
            (StepEvidence::Unfinished(observed), Some(terminal_line)) => {
                return Err(GoInterruptionRefusal::MissingFailure {
                    step: self.step,
                    line: self.line,
                    observed: *observed,
                    terminal_line,
                });
            }
            (StepEvidence::Unfinished(observed), None) => {
                return Err(GoInterruptionRefusal::StepNotEntered {
                    step: self.step,
                    line: self.line,
                    observed: *observed,
                });
            }
            (StepEvidence::AllStepsPassed, _) => {
                return Err(GoInterruptionRefusal::BodyPassed {
                    step: self.step,
                    line: self.line,
                });
            }
        };
        if self.step != observed {
            return Err(GoInterruptionRefusal::WrongStep {
                step: self.step,
                line: self.line,
                observed,
                observed_line,
            });
        }
        let trace = self
            .trace
            .map_position(|location| frame_go_position(location, package, directory));
        Ok(BoundGoInterruption {
            step: self.step,
            trace: Box::new(trace),
        })
    }
}
