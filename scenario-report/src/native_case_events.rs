//! A catalog case's native lifecycle and the steps it records while active.

use std::collections::{BTreeMap, btree_map::Entry};
use std::num::ParseIntError;
use std::time::{Duration, TryFromFloatSecsError};

use given_when_then::scenario_catalog::{AddressedStep, ScenarioSteps, UnresolvedStep};
use given_when_then::scenario_run::{RecordedStep, ScenarioProgress, StepAddress};
use given_when_then_names::steps::RecordedStepRefusal;
use jiff::Timestamp;
use serde::{Deserialize, de::value::StrDeserializer};
use thiserror::Error;

use super::native_catalog::NativeStep;

const STEP_ENTRY_ACTION: &str = "entered";

/// One case's lifecycle as its runner reported it, ending in the runner's verdict for the case.
#[derive(Default)]
pub(super) enum CaseEvents<Verdict: CaseVerdict> {
    #[default]
    Absent,
    AwaitingBinding {
        run_line: usize,
        evidence: Verdict::Evidence,
    },
    Started {
        run_line: usize,
        binding_line: usize,
        evidence: Verdict::Evidence,
    },
    Finished {
        run_line: usize,
        line: usize,
        terminal: CaseTerminal<Verdict>,
        evidence: Verdict::Evidence,
    },
}

#[derive(Default)]
pub(super) struct CaseEvidence {
    pub(super) output: String,
    // Runners may report attributes out of step order.
    attributes: BTreeMap<StepAddress, ObservedStep>,
}

pub(super) enum CaseTerminal<Verdict> {
    Result(CaseEnd<Verdict>),
    Skip,
}

impl<Verdict: CaseVerdict> CaseTerminal<Verdict> {
    pub(super) fn action(&self) -> &'static str {
        match self {
            Self::Result(end) => end.result.action(),
            Self::Skip => "skip",
        }
    }
}

pub(super) enum TerminalEvent<Verdict> {
    Result {
        result: Verdict,
        time: Option<Timestamp>,
        elapsed: f64,
    },
    Skip,
}

/// A runner's verdict for a finished case, named by the event that carried it.
pub(super) trait CaseVerdict {
    type Evidence: Default;

    fn action(&self) -> &'static str;
}

impl<Verdict: CaseVerdict> TerminalEvent<Verdict> {
    fn action(&self) -> &'static str {
        match self {
            Self::Result { result, .. } => result.action(),
            Self::Skip => "skip",
        }
    }

    fn into_terminal(self) -> Result<CaseTerminal<Verdict>, NativeEventRefusal> {
        match self {
            Self::Skip => Ok(CaseTerminal::Skip),
            Self::Result {
                result,
                time,
                elapsed,
            } => {
                let duration = Duration::try_from_secs_f64(elapsed)
                    .map_err(|source| NativeEventRefusal::Duration { elapsed, source })?;
                let completed_at = time.ok_or(NativeEventRefusal::MissingTime)?;
                Ok(CaseTerminal::Result(CaseEnd {
                    result,
                    duration,
                    completed_at,
                }))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct CaseEnd<Verdict> {
    pub(super) result: Verdict,
    pub(super) duration: Duration,
    pub(super) completed_at: Timestamp,
}

#[derive(Clone, Copy)]
enum Attribute {
    Entered,
    Outcome(StepOutcome),
}

impl From<Attribute> for &'static str {
    fn from(attribute: Attribute) -> Self {
        match attribute {
            Attribute::Entered => STEP_ENTRY_ACTION,
            Attribute::Outcome(outcome) => outcome.into(),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, strum::IntoStaticStr)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
enum StepOutcome {
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Copy)]
pub(super) struct StepAttribute {
    pub(super) step: RecordedStep,
    action: Attribute,
    pub(super) line: usize,
}

impl StepAttribute {
    pub(super) fn action(self) -> &'static str {
        self.action.into()
    }
}

struct ObservedStep {
    step: RecordedStep,
    attributes: StepAttributes,
}

#[derive(Clone, Copy)]
enum StepAttributes {
    Entered {
        line: usize,
    },
    Outcome {
        outcome: StepOutcome,
        line: usize,
    },
    Completed {
        entry_line: usize,
        outcome: StepOutcome,
        outcome_line: usize,
    },
}

pub(super) enum StepEvidence<'catalog, Step = NativeStep> {
    AllStepsPassed,
    Unfinished(UnfinishedStep),
    Failed {
        declaration: AddressedStep<'catalog, Step>,
        line: usize,
    },
}

impl<Step> StepEvidence<'_, Step> {
    pub(super) fn progress(&self) -> ScenarioProgress {
        match self {
            Self::AllStepsPassed => ScenarioProgress::AllStepsPassed,
            Self::Unfinished(step) => step.progress(),
            Self::Failed { declaration, .. } => ScenarioProgress::InStep {
                step: declaration.recorded.address(),
            },
        }
    }
}

/// The first step for which a case has no successful outcome.
#[derive(Clone, Copy, Debug, Error)]
pub enum UnfinishedStep {
    #[error("{step} has no recorded entry or outcome")]
    Unrecorded { step: RecordedStep },
    #[error("{step} was entered on line {line} and has no recorded outcome")]
    Entered { step: RecordedStep, line: usize },
    #[error("{step} reported skip on line {line}")]
    Skipped { step: RecordedStep, line: usize },
}

impl UnfinishedStep {
    pub(super) fn progress(self) -> ScenarioProgress {
        match self {
            Self::Unrecorded { step } => ScenarioProgress::BeforeStep {
                step: step.address(),
            },
            Self::Entered { step, .. } => ScenarioProgress::InStep {
                step: step.address(),
            },
            Self::Skipped { step, .. } => ScenarioProgress::SkippedStep {
                step: step.address(),
            },
        }
    }
}

/// Why a native event cannot be attributed to a catalog case.
#[derive(Debug, Error)]
pub enum NativeEventRefusal {
    #[error(
        "The expected native test for case {address:?} reported {action} without a scenario case binding. Its run event was on line {run_line}"
    )]
    MissingBinding {
        address: String,
        action: &'static str,
        run_line: usize,
    },
    #[error("The expected native test for case {address:?} reported {action} before its run event")]
    BeforeRun {
        address: String,
        action: &'static str,
    },
    #[error(
        "The expected native test for case {address:?} reported {action} after its terminal event on line {terminal_line}"
    )]
    AfterTerminal {
        address: String,
        action: &'static str,
        terminal_line: usize,
    },
    #[error(
        "The expected native test for case {address:?} reported another run after starting on line {run_line}"
    )]
    RepeatedRun { address: String, run_line: usize },
    #[error("Case {address:?} repeated its binding from line {first}")]
    RepeatedBinding { address: String, first: usize },
    #[error(
        "Invalid step attribute {value:?}. Expected phase:action or phase:label:ordinal:action"
    )]
    StepAttribute { value: String },
    #[error("Invalid word in step attribute {value:?}: {source}")]
    StepAttributeWord {
        value: String,
        #[source]
        source: serde::de::value::Error,
    },
    #[error(
        "Invalid number in step attribute {value:?}. Use a positive decimal without leading zeros, and leave out `#1`"
    )]
    StepNumberSpelling { value: String },
    #[error("Invalid number in step attribute {value:?}: {source}")]
    StepNumber {
        value: String,
        #[source]
        source: ParseIntError,
    },
    #[error("Step attribute {value:?} repeats Given, which a scenario declares once")]
    StepRepeatedGiven { value: String },
    #[error(
        "Step {first} reported {first_action:?} on line {first_line}, but the attribute {value:?} gives the same address a different label"
    )]
    StepLabelConflict {
        first: RecordedStep,
        first_action: &'static str,
        first_line: usize,
        value: String,
    },
    #[error("Repeated step attribute {value:?}, first at line {first}")]
    RepeatedAttribute { value: String, first: usize },
    #[error(
        "Step attribute {value:?} and {first_action:?} on line {first} give multiple outcomes for the same step"
    )]
    MultipleStepOutcomes {
        value: String,
        first_action: &'static str,
        first: usize,
    },
    #[error("Native test completion has no timestamp")]
    MissingTime,
    #[error("Invalid elapsed seconds {elapsed}: {source}")]
    Duration {
        elapsed: f64,
        #[source]
        source: TryFromFloatSecsError,
    },
}

#[derive(Debug, Error)]
pub enum NativeStepsRefusal {
    #[error("Attribute {action:?} on line {line} disagrees with the catalog. {source}")]
    UnresolvedStep {
        action: &'static str,
        line: usize,
        #[source]
        source: UnresolvedStep,
    },
    #[error(
        "Step {step} reported {action:?} on line {line}, but earlier step {missing} has no attributes"
    )]
    MissingEarlierStep {
        step: RecordedStep,
        missing: RecordedStep,
        action: &'static str,
        line: usize,
    },
    #[error("Step {step} reported {action:?} on line {line} without an entry")]
    OutcomeWithoutEntry {
        step: RecordedStep,
        action: &'static str,
        line: usize,
    },
    #[error(
        "Step {step} reported {action:?} on line {line}. Earlier step {stopped} reported {stop_action:?} on line {stop_line} and did not pass"
    )]
    AfterStoppingStep {
        step: RecordedStep,
        action: &'static str,
        line: usize,
        stopped: RecordedStep,
        stop_action: &'static str,
        stop_line: usize,
    },
    #[error("Step {step} reported {action:?} on line {line} after all declared steps passed")]
    AfterLastStep {
        step: RecordedStep,
        action: &'static str,
        line: usize,
    },
}

impl<Verdict: CaseVerdict> CaseEvents<Verdict> {
    pub(super) fn start(&mut self, address: &str, line: usize) -> Result<(), NativeEventRefusal> {
        match self {
            Self::Absent => {
                *self = Self::AwaitingBinding {
                    run_line: line,
                    evidence: Verdict::Evidence::default(),
                };
                Ok(())
            }
            Self::AwaitingBinding { run_line, .. } | Self::Started { run_line, .. } => {
                Err(NativeEventRefusal::RepeatedRun {
                    address: address.to_owned(),
                    run_line: *run_line,
                })
            }
            Self::Finished { line, .. } => Err(after_terminal(address, "run", *line)),
        }
    }

    pub(super) fn bind(&mut self, address: &str, line: usize) -> Result<(), NativeEventRefusal> {
        match self {
            Self::AwaitingBinding { run_line, evidence } => {
                *self = Self::Started {
                    run_line: *run_line,
                    binding_line: line,
                    evidence: std::mem::take(evidence),
                };
                Ok(())
            }
            Self::Absent => Err(before_run(address, "case binding")),
            Self::Started { binding_line, .. } => Err(NativeEventRefusal::RepeatedBinding {
                address: address.to_owned(),
                first: *binding_line,
            }),
            Self::Finished { line, .. } => Err(after_terminal(address, "case binding", *line)),
        }
    }

    pub(super) fn active(
        &mut self,
        address: &str,
        action: &'static str,
    ) -> Result<&mut Verdict::Evidence, NativeEventRefusal> {
        match self {
            Self::AwaitingBinding { evidence, .. } | Self::Started { evidence, .. } => Ok(evidence),
            Self::Absent => Err(before_run(address, action)),
            Self::Finished { line, .. } => Err(after_terminal(address, action, *line)),
        }
    }

    pub(super) fn finish(
        &mut self,
        address: &str,
        event: TerminalEvent<Verdict>,
        line: usize,
    ) -> Result<(), NativeEventRefusal> {
        match self {
            Self::Started {
                run_line, evidence, ..
            } => {
                *self = Self::Finished {
                    run_line: *run_line,
                    line,
                    terminal: event.into_terminal()?,
                    evidence: std::mem::take(evidence),
                };
                Ok(())
            }
            Self::AwaitingBinding { run_line, .. } => Err(NativeEventRefusal::MissingBinding {
                address: address.to_owned(),
                action: event.action(),
                run_line: *run_line,
            }),
            Self::Absent => Err(before_run(address, event.action())),
            Self::Finished { line, .. } => Err(after_terminal(address, event.action(), *line)),
        }
    }
}

fn before_run(address: &str, action: &'static str) -> NativeEventRefusal {
    NativeEventRefusal::BeforeRun {
        address: address.to_owned(),
        action,
    }
}

fn after_terminal(address: &str, action: &'static str, terminal_line: usize) -> NativeEventRefusal {
    NativeEventRefusal::AfterTerminal {
        address: address.to_owned(),
        action,
        terminal_line,
    }
}

impl CaseEvidence {
    pub(super) fn first_step_attribute(&self) -> Option<StepAttribute> {
        self.attributes
            .values()
            .map(ObservedStep::first_attribute)
            .min_by_key(|attribute| attribute.line)
    }

    pub(super) fn record_attribute(
        &mut self,
        value: &str,
        line: usize,
    ) -> Result<(), NativeEventRefusal> {
        let attribute = parse_step_attribute(value, line)?;
        match self.attributes.entry(attribute.step.address()) {
            Entry::Vacant(slot) => {
                let attributes = match attribute.action {
                    Attribute::Entered => StepAttributes::Entered { line },
                    Attribute::Outcome(outcome) => StepAttributes::Outcome { outcome, line },
                };
                slot.insert(ObservedStep {
                    step: attribute.step,
                    attributes,
                });
                Ok(())
            }
            Entry::Occupied(mut slot) => slot.get_mut().record(attribute, value),
        }
    }

    pub(super) fn steps<'catalog, Step>(
        &self,
        catalog: &'catalog ScenarioSteps<Step>,
    ) -> Result<StepEvidence<'catalog, Step>, NativeStepsRefusal> {
        let mut observations = self.attributes.values();
        for declaration in catalog.ordered() {
            let declared = declaration.recorded;
            let Some(observed) = observations.next() else {
                return Ok(StepEvidence::Unfinished(UnfinishedStep::Unrecorded {
                    step: declared,
                }));
            };
            if observed.step != declared {
                let attribute = observed.first_attribute();
                return Err(misplaced_step_attribute(
                    catalog,
                    attribute,
                    NativeStepsRefusal::MissingEarlierStep {
                        step: attribute.step,
                        missing: declared,
                        action: attribute.action.into(),
                        line: attribute.line,
                    },
                ));
            }
            let (stopped, stop_action, stop_line) = match observed.attributes {
                StepAttributes::Entered { line } => (
                    StepEvidence::Unfinished(UnfinishedStep::Entered {
                        step: declared,
                        line,
                    }),
                    Attribute::Entered,
                    line,
                ),
                StepAttributes::Outcome { outcome, line } => {
                    return Err(NativeStepsRefusal::OutcomeWithoutEntry {
                        step: declared,
                        action: outcome.into(),
                        line,
                    });
                }
                StepAttributes::Completed {
                    outcome: StepOutcome::Passed,
                    ..
                } => continue,
                StepAttributes::Completed {
                    outcome: StepOutcome::Failed,
                    outcome_line: line,
                    ..
                } => (
                    StepEvidence::Failed { declaration, line },
                    Attribute::Outcome(StepOutcome::Failed),
                    line,
                ),
                StepAttributes::Completed {
                    outcome: StepOutcome::Skipped,
                    outcome_line: line,
                    ..
                } => (
                    StepEvidence::Unfinished(UnfinishedStep::Skipped {
                        step: declared,
                        line,
                    }),
                    Attribute::Outcome(StepOutcome::Skipped),
                    line,
                ),
            };
            if let Some(extra) = observations.next() {
                let attribute = extra.first_attribute();
                return Err(misplaced_step_attribute(
                    catalog,
                    attribute,
                    NativeStepsRefusal::AfterStoppingStep {
                        step: attribute.step,
                        action: attribute.action.into(),
                        line: attribute.line,
                        stopped: declared,
                        stop_action: stop_action.into(),
                        stop_line,
                    },
                ));
            }
            return Ok(stopped);
        }

        if let Some(extra) = observations.next() {
            let attribute = extra.first_attribute();
            return Err(misplaced_step_attribute(
                catalog,
                attribute,
                NativeStepsRefusal::AfterLastStep {
                    step: attribute.step,
                    action: attribute.action.into(),
                    line: attribute.line,
                },
            ));
        }
        Ok(StepEvidence::AllStepsPassed)
    }
}

impl ObservedStep {
    fn record(&mut self, attribute: StepAttribute, value: &str) -> Result<(), NativeEventRefusal> {
        if self.step != attribute.step {
            let earlier = self.first_attribute();
            return Err(NativeEventRefusal::StepLabelConflict {
                first: earlier.step,
                first_action: earlier.action.into(),
                first_line: earlier.line,
                value: value.to_owned(),
            });
        }

        self.attributes = match (self.attributes, attribute.action) {
            (StepAttributes::Entered { line: entry_line }, Attribute::Outcome(outcome)) => {
                StepAttributes::Completed {
                    entry_line,
                    outcome,
                    outcome_line: attribute.line,
                }
            }
            (
                StepAttributes::Outcome {
                    outcome,
                    line: outcome_line,
                },
                Attribute::Entered,
            ) => StepAttributes::Completed {
                entry_line: attribute.line,
                outcome,
                outcome_line,
            },
            (
                StepAttributes::Entered { line: first }
                | StepAttributes::Completed {
                    entry_line: first, ..
                },
                Attribute::Entered,
            ) => {
                return Err(NativeEventRefusal::RepeatedAttribute {
                    value: value.to_owned(),
                    first,
                });
            }
            (
                StepAttributes::Outcome {
                    outcome,
                    line: first,
                }
                | StepAttributes::Completed {
                    outcome,
                    outcome_line: first,
                    ..
                },
                Attribute::Outcome(reported),
            ) => {
                if reported == outcome {
                    return Err(NativeEventRefusal::RepeatedAttribute {
                        value: value.to_owned(),
                        first,
                    });
                }
                return Err(NativeEventRefusal::MultipleStepOutcomes {
                    value: value.to_owned(),
                    first_action: outcome.into(),
                    first,
                });
            }
        };
        Ok(())
    }

    fn first_attribute(&self) -> StepAttribute {
        let (action, line) = match self.attributes {
            StepAttributes::Entered { line } => (Attribute::Entered, line),
            StepAttributes::Outcome { outcome, line } => (Attribute::Outcome(outcome), line),
            StepAttributes::Completed {
                entry_line,
                outcome,
                outcome_line,
            } if outcome_line < entry_line => (Attribute::Outcome(outcome), outcome_line),
            StepAttributes::Completed { entry_line, .. } => (Attribute::Entered, entry_line),
        };
        StepAttribute {
            step: self.step,
            action,
            line,
        }
    }
}

fn misplaced_step_attribute<Step>(
    catalog: &ScenarioSteps<Step>,
    attribute: StepAttribute,
    declared: NativeStepsRefusal,
) -> NativeStepsRefusal {
    match catalog.resolve_recorded_step(attribute.step) {
        Ok(_) => declared,
        Err(source) => NativeStepsRefusal::UnresolvedStep {
            action: attribute.action.into(),
            line: attribute.line,
            source,
        },
    }
}

fn parse_step_attribute(value: &str, line: usize) -> Result<StepAttribute, NativeEventRefusal> {
    let (address, action) =
        value
            .rsplit_once(':')
            .ok_or_else(|| NativeEventRefusal::StepAttribute {
                value: value.to_owned(),
            })?;
    let step = read_step_address(address, value)?;
    let action = match action {
        STEP_ENTRY_ACTION => Attribute::Entered,
        outcome => Attribute::Outcome(
            StepOutcome::deserialize(StrDeserializer::new(outcome)).map_err(|source| {
                NativeEventRefusal::StepAttributeWord {
                    value: value.to_owned(),
                    source,
                }
            })?,
        ),
    };
    Ok(StepAttribute { step, action, line })
}

/// Reads the address and quotes the full event value on refusal.
pub(super) fn read_step_address(
    address: &str,
    value: &str,
) -> Result<RecordedStep, NativeEventRefusal> {
    address.parse().map_err(|source| {
        let value = value.to_owned();
        match source {
            RecordedStepRefusal::MissingOrdinal { .. } => {
                NativeEventRefusal::StepAttribute { value }
            }
            RecordedStepRefusal::Word { source, .. } => {
                NativeEventRefusal::StepAttributeWord { value, source }
            }
            RecordedStepRefusal::NumberSpelling { .. } => {
                NativeEventRefusal::StepNumberSpelling { value }
            }
            RecordedStepRefusal::Number { source, .. } => {
                NativeEventRefusal::StepNumber { value, source }
            }
            RecordedStepRefusal::RepeatedGiven { .. } => {
                NativeEventRefusal::StepRepeatedGiven { value }
            }
        }
    })
}
