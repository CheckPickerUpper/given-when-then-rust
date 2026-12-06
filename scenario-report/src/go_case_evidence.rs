//! Assertions and interrupted callbacks recorded for a Go case.

use thiserror::Error;

use super::go_assertions::{GoAssertionRefusal, GoAssertions};
use super::go_interrupted_step::{GoInterruptionRefusal, ObservedGoInterruption};
use super::native_case_events::{
    CaseEnd, CaseEvents, CaseEvidence, CaseTerminal, CaseVerdict, NativeEventRefusal,
};

#[derive(Default)]
pub(super) struct GoCaseEvidence {
    pub(super) native: CaseEvidence,
    pub(super) assertions: GoAssertions,
    pub(super) interruption: Option<ObservedGoInterruption>,
}

#[derive(Clone, Copy)]
pub(super) enum GoVerdict {
    Pass,
    Fail,
}

impl CaseVerdict for GoVerdict {
    type Evidence = GoCaseEvidence;

    fn action(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
        }
    }
}

/// Why a Go test event could not be bound to a catalog case.
#[derive(Debug, Error)]
pub enum GoEventRefusal {
    #[error(transparent)]
    Native(#[from] NativeEventRefusal),
    #[error(transparent)]
    Assertion(Box<GoAssertionRefusal>),
    #[error(transparent)]
    Interruption(Box<GoInterruptionRefusal>),
    #[error("Case binding names {address:?}, which is absent from the catalog")]
    UnknownCase { address: String },
    #[error(
        "Case {address:?} is declared as test {expected_test:?} in package {expected_package:?}"
    )]
    CaseName {
        address: String,
        expected_package: String,
        expected_test: String,
    },
}

impl CaseEvents<GoVerdict> {
    pub(super) fn record_parent_receipt(
        &mut self,
        test: &str,
        parent_line: usize,
        line: usize,
    ) -> Result<(), GoAssertionRefusal> {
        match self {
            Self::Finished {
                run_line,
                terminal:
                    CaseTerminal::Result(CaseEnd {
                        result: GoVerdict::Fail,
                        ..
                    }),
                evidence,
                ..
            } if *run_line > parent_line => {
                evidence.assertions.record_completion_receipt(test, line)
            }
            Self::Absent
            | Self::AwaitingBinding { .. }
            | Self::Started { .. }
            | Self::Finished { .. } => Err(GoAssertionRefusal::InactiveChild {
                test: test.to_owned(),
            }),
        }
    }
}

impl GoCaseEvidence {
    pub(super) fn record_interruption(
        &mut self,
        value: &str,
        line: usize,
    ) -> Result<(), GoEventRefusal> {
        let interruption = ObservedGoInterruption::read(value, line)?;
        if let Some(first) = &self.interruption {
            return Err(GoEventRefusal::Interruption(Box::new(
                GoInterruptionRefusal::Repeated {
                    step: interruption.step,
                    line,
                    first_step: first.step,
                    first_line: first.line,
                },
            )));
        }
        self.interruption = Some(interruption);
        Ok(())
    }
}
