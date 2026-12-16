//! Decode Go assertion attributes and join them with the case that recorded them.

use std::fmt;

use camino::Utf8Path;
use given_when_then::expectation::{
    AssertionPolarity, ExpectationFailure, UnexpectedPassAssertion,
};
use given_when_then::matchers::MatcherId;
use given_when_then::panic_location::{AssertionLocation, CallSiteNotFound, StepCallSite};
use given_when_then::scenario_catalog::{ScenarioSteps, UnresolvedStep};
use given_when_then::scenario_run::{
    AttemptOutcome, ExpectedFailure, NativeAssertion, NativeMark, RecordedStep, StepPhase,
    UnexpectedPass,
};
use serde::{Deserialize, de::DeserializeOwned};
use thiserror::Error;

use super::code_frame::{FramedPosition, GoLocation, frame_go_position};
use super::go_case_evidence::GoVerdict;
use super::go_catalog::GoWrittenScenario;
use super::native_case_events::{
    NativeEventRefusal, StepEvidence, UnfinishedStep, read_step_address,
};

pub(super) const ASSERTION_ATTRIBUTE: &str = "given_when_then.expectation";
pub(super) const COMPLETION_ATTRIBUTE: &str = "given_when_then.expectation_completion";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum AssertionAttribute {
    Mismatch {
        matcher: MatcherId,
        polarity: AssertionPolarity,
        expected: String,
        received: String,
        location: GoLocation,
    },
    Refused {
        comparison: GoComparison,
        reason: String,
        location: GoLocation,
    },
    ExpectedMismatch {
        step: String,
        comparison: GoComparison,
        location: GoLocation,
    },
    UnexpectedPass {
        step: String,
        comparison: GoComparison,
        location: GoLocation,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoComparison {
    matcher: MatcherId,
    polarity: AssertionPolarity,
    expected: String,
    received: String,
}

impl From<GoComparison> for ExpectationFailure {
    fn from(comparison: GoComparison) -> Self {
        let GoComparison {
            matcher,
            polarity,
            expected,
            received,
        } = comparison;
        Self {
            matcher,
            polarity,
            expected,
            received,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompletionAttribute {
    pub(super) test: String,
}

pub(super) fn read_completion(value: &str) -> Result<CompletionAttribute, GoAssertionRefusal> {
    read_attribute(COMPLETION_ATTRIBUTE, value)
}

fn read_attribute<Value: DeserializeOwned>(
    key: &'static str,
    value: &str,
) -> Result<Value, GoAssertionRefusal> {
    serde_json::from_str(value).map_err(|source| GoAssertionRefusal::Decode {
        key,
        value: value.to_owned(),
        source,
    })
}

/// Why the report cannot accept a structured Go assertion or a completion receipt.
#[derive(Debug, Error)]
pub enum GoAssertionRefusal {
    #[error("Invalid {key} attribute value {value:?}: {source}")]
    Decode {
        key: &'static str,
        value: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("Invalid marked assertion step {step:?}: {source}")]
    StepAddress {
        step: String,
        #[source]
        source: Box<NativeEventRefusal>,
    },
    #[error("Marked Go assertions need a Then step, got {step}")]
    StepPhase { step: RecordedStep },
    #[error("The marked assertion on line {line} names an invalid step: {source}")]
    UndeclaredStep {
        line: usize,
        #[source]
        source: UnresolvedStep,
    },
    #[error("A marked assertion was already reported on line {first}")]
    RepeatedMarker { first: usize },
    #[error("A completion receipt for {test:?} was already reported on line {first}")]
    RepeatedReceipt { test: String, first: usize },
    #[error(
        "The completion receipt names {test:?}, which is absent from this package's declared cases"
    )]
    UnknownReceipt { test: String },
    #[error("The completion receipt for {test:?} belongs to native parent {expected_parent:?}")]
    ReceiptParent {
        test: String,
        expected_parent: String,
    },
    #[error(
        "The parent is outside its active run while reporting a completion receipt for {test:?}"
    )]
    InactiveParent { test: String },
    #[error(
        "The completion receipt for {test:?} needs that child to have run under the active parent and finished with native failure"
    )]
    InactiveChild { test: String },
    #[error("The completion receipt from {test:?} needs its active catalog-bound native test")]
    InactiveChildReceipt { test: String },
    #[error("The completion receipt names {test:?}, which recorded no unexpected-pass marker")]
    MissingUnexpectedMarker { test: String },
    #[error(
        "Go recorded a marked comparison in {marked_step} on line {assertion_line}, but {stop}. {end}"
    )]
    IncompleteMarkedBody {
        assertion_line: usize,
        marked_step: RecordedStep,
        stop: GoMarkedBodyStop,
        end: GoMarkedCaseEnd,
    },
    #[error(
        "Go reported {terminal} on line {terminal_line} after recording a failing assertion on line {assertion_line}"
    )]
    ContradictoryResult {
        terminal: &'static str,
        terminal_line: usize,
        assertion_line: usize,
    },
    #[error(
        "Go reported {terminal} on line {terminal_line} after an unexpected-pass receipt on line {receipt_line}"
    )]
    ContradictoryCompletion {
        terminal: &'static str,
        terminal_line: usize,
        receipt_line: usize,
    },
}

/// Why a marked comparison cannot have been finalized.
#[derive(Debug, Error)]
pub enum GoMarkedBodyStop {
    #[error(transparent)]
    Unfinished(UnfinishedStep),
    #[error("{step} reported failure on line {line}")]
    Failed { step: RecordedStep, line: usize },
}

/// The native run or terminal event accompanying an incomplete case body.
#[derive(Debug)]
pub enum GoMarkedCaseEnd {
    Unfinished { run_line: usize },
    Finished { action: &'static str, line: usize },
}

impl fmt::Display for GoMarkedCaseEnd {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unfinished { run_line } => write!(
                formatter,
                "The native test started on line {run_line} and has no terminal event"
            ),
            Self::Finished { action, line } => {
                write!(formatter, "Go reported {action} on line {line}")
            }
        }
    }
}

struct LoggedAssertion {
    line: usize,
    assertion: NativeAssertion<GoLocation>,
}

struct MarkedAssertion {
    line: usize,
    step: RecordedStep,
    result: NativeMark,
    comparison: ExpectationFailure,
    location: GoLocation,
}

#[derive(Default)]
pub(super) struct GoAssertions {
    ordinary: Vec<LoggedAssertion>,
    marker: Option<MarkedAssertion>,
    receipt: Option<usize>,
}

pub(super) struct GoAssertionSource<'source> {
    pub(super) package: &'source str,
    pub(super) directory: Option<&'source Utf8Path>,
}

impl<'source> GoAssertionSource<'source> {
    pub(super) fn for_written(package: &'source str, written: &'source GoWrittenScenario) -> Self {
        Self {
            package,
            directory: written.source_directory(),
        }
    }
}

pub(super) enum GoAssertionOutcome {
    Confirmed(AttemptOutcome<FramedPosition>),
    Observations(Vec<NativeAssertion<FramedPosition>>),
}

impl GoAssertions {
    pub(super) fn record(&mut self, value: &str, line: usize) -> Result<(), GoAssertionRefusal> {
        let (step, comparison, location, result) = match read_attribute(ASSERTION_ATTRIBUTE, value)?
        {
            AssertionAttribute::Mismatch {
                matcher,
                polarity,
                expected,
                received,
                location,
            } => {
                self.ordinary.push(LoggedAssertion {
                    line,
                    assertion: NativeAssertion::Mismatch {
                        comparison: ExpectationFailure {
                            matcher,
                            polarity,
                            expected,
                            received,
                        },
                        position: location,
                        call_site: StepCallSite::not_recorded(),
                    },
                });
                return Ok(());
            }
            AssertionAttribute::Refused {
                comparison,
                reason,
                location,
            } => {
                self.ordinary.push(LoggedAssertion {
                    line,
                    assertion: NativeAssertion::Refused {
                        comparison: comparison.into(),
                        reason,
                        position: location,
                        call_site: StepCallSite::not_recorded(),
                    },
                });
                return Ok(());
            }
            AssertionAttribute::ExpectedMismatch {
                step,
                comparison,
                location,
            } => (step, comparison, location, NativeMark::ExpectedMismatch),
            AssertionAttribute::UnexpectedPass {
                step,
                comparison,
                location,
            } => (step, comparison, location, NativeMark::UnexpectedPass),
        };
        if let Some(first) = &self.marker {
            return Err(GoAssertionRefusal::RepeatedMarker { first: first.line });
        }
        let recorded =
            read_step_address(&step, &step).map_err(|source| GoAssertionRefusal::StepAddress {
                step,
                source: Box::new(source),
            })?;
        if recorded.phase != StepPhase::Then {
            return Err(GoAssertionRefusal::StepPhase { step: recorded });
        }
        self.marker = Some(MarkedAssertion {
            line,
            step: recorded,
            result,
            comparison: comparison.into(),
            location,
        });
        Ok(())
    }

    pub(super) fn record_completion_receipt(
        &mut self,
        test: &str,
        line: usize,
    ) -> Result<(), GoAssertionRefusal> {
        match &self.marker {
            Some(MarkedAssertion {
                result: NativeMark::UnexpectedPass,
                ..
            }) => {}
            Some(MarkedAssertion {
                result: NativeMark::ExpectedMismatch,
                ..
            })
            | None => {
                return Err(GoAssertionRefusal::MissingUnexpectedMarker {
                    test: test.to_owned(),
                });
            }
        }
        if let Some(first) = self.receipt {
            return Err(GoAssertionRefusal::RepeatedReceipt {
                test: test.to_owned(),
                first,
            });
        }
        self.receipt = Some(line);
        Ok(())
    }

    pub(super) fn for_case<Step>(
        self,
        catalog: &ScenarioSteps<Step>,
        steps: &StepEvidence<'_>,
        end: GoMarkedCaseEnd,
    ) -> Result<CheckedGoAssertions, GoAssertionRefusal> {
        if let Some(marker) = &self.marker {
            catalog
                .resolve_recorded_step(marker.step)
                .map_err(|source| GoAssertionRefusal::UndeclaredStep {
                    line: marker.line,
                    source,
                })?;
            let stop = match steps {
                StepEvidence::AllStepsPassed => return Ok(CheckedGoAssertions(self)),
                StepEvidence::Unfinished(step) => GoMarkedBodyStop::Unfinished(*step),
                StepEvidence::Failed { declaration, line } => GoMarkedBodyStop::Failed {
                    step: declaration.recorded,
                    line: *line,
                },
            };
            return Err(GoAssertionRefusal::IncompleteMarkedBody {
                assertion_line: marker.line,
                marked_step: marker.step,
                stop,
                end,
            });
        }
        Ok(CheckedGoAssertions(self))
    }

    pub(super) fn observations(
        self,
        source: &GoAssertionSource<'_>,
    ) -> Vec<NativeAssertion<FramedPosition>> {
        self.ordinary
            .into_iter()
            .map(|logged| {
                logged
                    .assertion
                    .map_position(|location| frame_position(location, source))
            })
            .chain(self.marker.map(|marker| NativeAssertion::Marked {
                step: marker.step,
                result: marker.result,
                comparison: marker.comparison,
                position: frame_position(marker.location, source),
                call_site: StepCallSite::not_recorded(),
            }))
            .collect()
    }
}

/// Bound observations whose marker, if present, has a completed scenario body.
pub(super) struct CheckedGoAssertions(GoAssertions);

impl CheckedGoAssertions {
    pub(super) fn observations(
        self,
        source: &GoAssertionSource<'_>,
    ) -> Vec<NativeAssertion<FramedPosition>> {
        self.0.observations(source)
    }

    fn check_nonfailure(
        &self,
        terminal: &'static str,
        terminal_line: usize,
    ) -> Result<(), GoAssertionRefusal> {
        if let Some(receipt_line) = self.0.receipt {
            return Err(GoAssertionRefusal::ContradictoryCompletion {
                terminal,
                terminal_line,
                receipt_line,
            });
        }
        match self.0.ordinary.first() {
            None => Ok(()),
            Some(assertion) => Err(GoAssertionRefusal::ContradictoryResult {
                terminal,
                terminal_line,
                assertion_line: assertion.line,
            }),
        }
    }

    pub(super) fn skipped(
        self,
        terminal_line: usize,
        source: &GoAssertionSource<'_>,
    ) -> Result<Vec<NativeAssertion<FramedPosition>>, GoAssertionRefusal> {
        self.check_nonfailure("skip", terminal_line)?;
        Ok(self.observations(source))
    }

    pub(super) fn finish(
        mut self,
        terminal: GoVerdict,
        terminal_line: usize,
        source: &GoAssertionSource<'_>,
    ) -> Result<GoAssertionOutcome, GoAssertionRefusal> {
        match terminal {
            GoVerdict::Pass => self.check_nonfailure("pass", terminal_line)?,
            GoVerdict::Fail if !self.0.ordinary.is_empty() => {
                return Ok(GoAssertionOutcome::Observations(self.observations(source)));
            }
            GoVerdict::Fail => {}
        }
        let Some(marker) = self.0.marker.take() else {
            return Ok(GoAssertionOutcome::Observations(Vec::new()));
        };
        match (terminal, marker.result, self.0.receipt) {
            (GoVerdict::Pass, NativeMark::ExpectedMismatch, _) => {
                Ok(GoAssertionOutcome::Confirmed(AttemptOutcome::NotYetProven(
                    Box::new(ExpectedFailure {
                        step: marker.step.position,
                        failure: marker.comparison,
                        location: marked_location(marker.location, source),
                        because: None,
                    }),
                )))
            }
            (GoVerdict::Fail, NativeMark::UnexpectedPass, Some(_)) => {
                let ExpectationFailure {
                    matcher,
                    polarity,
                    expected,
                    received,
                } = marker.comparison;
                Ok(GoAssertionOutcome::Confirmed(
                    AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
                        step: marker.step.position,
                        assertion: UnexpectedPassAssertion {
                            matcher,
                            polarity,
                            expected,
                            received,
                        },
                        location: marked_location(marker.location, source),
                        because: None,
                    })),
                ))
            }
            (
                GoVerdict::Pass | GoVerdict::Fail,
                NativeMark::ExpectedMismatch | NativeMark::UnexpectedPass,
                _,
            ) => {
                self.0.marker = Some(marker);
                Ok(GoAssertionOutcome::Observations(self.observations(source)))
            }
        }
    }
}

fn marked_location(
    location: GoLocation,
    source: &GoAssertionSource<'_>,
) -> AssertionLocation<FramedPosition> {
    AssertionLocation {
        position: frame_position(location, source),
        call_site: StepCallSite::NotFound(CallSiteNotFound::NotRecordedByRunner),
    }
}

fn frame_position(location: GoLocation, source: &GoAssertionSource<'_>) -> FramedPosition {
    frame_go_position(location, source.package, source.directory)
}
