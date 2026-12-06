//! Join verified Go retry captures to the case results from the initial run.

mod capture;

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptNumber, ScenarioCase};
use thiserror::Error;

use self::capture::GoRetryCapture;
pub(super) use self::capture::read_go_retries;
use super::{
    GoCaseDeclaration, GoCaseJoin, GoJoinSelection, GoRunRefusal, go_run_output,
    package_start_refusal,
};
use crate::attempt_records::{AttemptSequence, NativeAttemptResult, native_attempt_result};
use crate::run_facts::{GoInvocationOutcome, GoRetryInvocation};
use crate::run_report::{
    CaseOutcome, IncompleteOutput, IncompleteReason, RecordedAttempt, RecordedAttempts, ReportCase,
    StatusKind, attempt_status,
};
use crate::test_selection::Exclusion;

/// Whether rendering requires the retry history that the Go test command promised to save.
#[derive(Clone, Copy)]
pub enum GoRetryHistory {
    IfPresent,
    Required,
}

/// Why a retry cannot be assigned to the case and attempt it names.
#[derive(Debug, Error)]
pub enum GoRetryRefusal {
    #[error("{path} uses retry schema version {version}. This renderer reads version 1.")]
    Version { path: Utf8PathBuf, version: u64 },
    #[error("{path} names unknown Go case {case:?} for retry {index}")]
    UnknownCase {
        path: Utf8PathBuf,
        case: String,
        index: NonZeroUsize,
    },
    #[error("{path} records attempt {observed} of {case:?} where attempt {expected} belongs")]
    Number {
        path: Utf8PathBuf,
        case: String,
        expected: NonZeroUsize,
        observed: NonZeroUsize,
    },
    #[error("{path} must select only {expected:?}. It selects {selected:?}")]
    Selection {
        path: Utf8PathBuf,
        expected: String,
        selected: String,
    },
    #[error("{path} needs one schema version 2 Go invocation for {case:?}")]
    MissingExactSelection { path: Utf8PathBuf, case: String },
    #[error("{path} records workspace {found:?}. The initial Go run used {expected:?}")]
    Workspace {
        path: Utf8PathBuf,
        expected: Utf8PathBuf,
        found: Utf8PathBuf,
    },
    #[error("{path} records package patterns {found:?}. The initial Go run used {expected:?}")]
    PackagePatterns {
        path: Utf8PathBuf,
        expected: Vec<String>,
        found: Vec<String>,
    },
    #[error(
        "{path} records tags {found_tags:?} and skip policy {found_skip:?}. The initial Go run used tags {expected_tags:?} and skip policy {expected_skip:?}"
    )]
    RunOptions {
        path: Utf8PathBuf,
        expected_tags: String,
        found_tags: String,
        expected_skip: crate::run_facts::GoSkipPolicy,
        found_skip: crate::run_facts::GoSkipPolicy,
    },
    #[error("{path} records retry arguments {recorded:?}. The selected case requires {expected:?}")]
    Arguments {
        path: Utf8PathBuf,
        recorded: Vec<String>,
        expected: Vec<String>,
    },
    #[error("{path} contains {bytes} bytes for a retry that could not start Go")]
    OutputBeforeStart { path: Utf8PathBuf, bytes: u64 },
    #[error("{path} retries {case:?} at attempt {number}. The preceding attempt was {previous}")]
    PreviousResult {
        path: Utf8PathBuf,
        case: String,
        number: NonZeroUsize,
        previous: StatusKind,
    },
    #[error("{path} has a retry verdict of {status} for {case:?}")]
    RetryResult {
        path: Utf8PathBuf,
        case: String,
        status: StatusKind,
    },
}

pub(super) struct GoRetryCaptures {
    root: Utf8PathBuf,
    cases: BTreeMap<String, Vec<GoRetryCapture>>,
    invocations: BTreeMap<NonZeroUsize, GoRetryInvocation>,
}

impl GoRetryCaptures {
    pub(super) fn into_invocations(self) -> Vec<GoRetryInvocation> {
        self.invocations.into_values().collect()
    }

    pub(super) fn join_case(
        &mut self,
        declaration: GoCaseDeclaration<'_>,
        address: ScenarioCase<&str>,
        case: ReportCase,
        source_directories: &BTreeMap<String, Option<Utf8PathBuf>>,
    ) -> Result<ReportCase, GoRunRefusal> {
        if self.cases.is_empty() {
            return Ok(case);
        }
        let id = address.to_string();
        let Some(retries) = self.cases.remove(&id) else {
            return Ok(case);
        };
        let mut attempts = retries.into_iter().peekable();
        let Some(first) = attempts.peek() else {
            return Ok(case);
        };
        let ReportCase {
            binary,
            native_test,
            outcome,
            mut native_assertions,
        } = case;
        let mut completed = match outcome {
            CaseOutcome::Ran {
                attempts: RecordedAttempts::Assigned(attempts),
            } => attempts,
            outcome @ (CaseOutcome::Ran {
                attempts: RecordedAttempts::Unassigned { .. },
            }
            | CaseOutcome::RejectedFlaky { .. }
            | CaseOutcome::NotRun { .. }
            | CaseOutcome::AuthoredSkipped { .. }
            | CaseOutcome::NativeSkipped { .. }
            | CaseOutcome::Incomplete { .. }
            | CaseOutcome::IncompleteRetry { .. }) => {
                return Err(previous_result(&self.root, first, &id, &outcome));
            }
        };
        completed.latest.saved.record.attempt = AttemptNumber::Go {
            number: NonZeroUsize::MIN,
        };
        while let Some(retry) = attempts.next() {
            let path = self.root.join(&retry.stream);
            if native_attempt_result(&completed.latest.saved.record.outcome)
                == NativeAttemptResult::Passed
            {
                return Err(refuse_retry(GoRetryRefusal::PreviousResult {
                    path,
                    case: id,
                    number: retry.number,
                    previous: attempt_status(&completed.latest.saved),
                }));
            }
            let JoinedGoRetry {
                result,
                number,
                stream,
            } = self.join_retry(retry, declaration, address, &path, source_directories)?;
            native_assertions = result.native_assertions;
            match result.outcome {
                CaseOutcome::Ran {
                    attempts: RecordedAttempts::Assigned(sequence),
                } => {
                    let mut next = sequence.latest;
                    next.saved.file = stream;
                    next.saved.record.attempt = AttemptNumber::Go { number };
                    let latest = std::mem::replace(&mut completed.latest, next);
                    completed.earlier.push(latest);
                }
                outcome @ (CaseOutcome::Ran {
                    attempts: RecordedAttempts::Unassigned { .. },
                }
                | CaseOutcome::RejectedFlaky { .. }
                | CaseOutcome::NotRun { .. }
                | CaseOutcome::AuthoredSkipped { .. }
                | CaseOutcome::NativeSkipped { .. }
                | CaseOutcome::Incomplete { .. }
                | CaseOutcome::IncompleteRetry { .. }) => {
                    if let Some(next) = attempts.peek() {
                        return Err(previous_result(&self.root, next, &id, &outcome));
                    }
                    let outcome = incomplete_retry(stream, completed, outcome, &path, &id)?;
                    return Ok(ReportCase {
                        binary,
                        native_test,
                        outcome,
                        native_assertions,
                    });
                }
            }
        }
        Ok(ReportCase {
            binary,
            native_test,
            outcome: CaseOutcome::Ran {
                attempts: RecordedAttempts::Assigned(completed),
            },
            native_assertions,
        })
    }

    fn join_retry(
        &mut self,
        mut retry: GoRetryCapture,
        declaration: GoCaseDeclaration<'_>,
        address: ScenarioCase<&str>,
        path: &Utf8Path,
        source_directories: &BTreeMap<String, Option<Utf8PathBuf>>,
    ) -> Result<JoinedGoRetry, GoRunRefusal> {
        let selection = GoJoinSelection::from(&retry.execution);
        let launch_refusal = package_start_refusal(&selection, declaration.package);
        let mut join = GoCaseJoin {
            run: &retry.run,
            selection,
            events: &mut retry.events,
            path,
        };
        let result = join.case(declaration, address)?;
        let outcome = match launch_refusal {
            Some(reason) => GoInvocationOutcome::CouldNotStart {
                reason: reason.to_owned(),
            },
            None => GoInvocationOutcome::Exited {
                exit: retry.run.exit,
            },
        };
        self.invocations.insert(
            retry.index,
            GoRetryInvocation {
                case: address.into(),
                attempt: retry.number,
                outcome,
                output: go_run_output(retry.events, retry.stderr, source_directories),
            },
        );
        Ok(JoinedGoRetry {
            result,
            number: retry.number,
            stream: retry.stream,
        })
    }
}

struct JoinedGoRetry {
    result: ReportCase,
    number: NonZeroUsize,
    stream: Utf8PathBuf,
}

fn incomplete_retry(
    stream: Utf8PathBuf,
    earlier: AttemptSequence<RecordedAttempt>,
    outcome: CaseOutcome,
    path: &Utf8Path,
    id: &str,
) -> Result<CaseOutcome, GoRunRefusal> {
    let (reason, text) = match outcome {
        CaseOutcome::Incomplete {
            reason,
            output: IncompleteOutput::Merged { text },
            ..
        } => (reason, text),
        CaseOutcome::NativeSkipped { progress, output } => {
            (IncompleteReason::GoRetrySkipped { progress }, output)
        }
        CaseOutcome::NotRun {
            exclusion: Exclusion::GoParentSkip,
        } => (IncompleteReason::NativeTestNotStarted, String::new()),
        case @ (CaseOutcome::Ran { .. }
        | CaseOutcome::RejectedFlaky { .. }
        | CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::Incomplete { .. }
        | CaseOutcome::IncompleteRetry { .. }) => {
            return Err(refuse_retry(GoRetryRefusal::RetryResult {
                path: path.to_owned(),
                case: id.to_owned(),
                status: StatusKind::from(case.status::<()>()),
            }));
        }
    };
    Ok(CaseOutcome::IncompleteRetry {
        reason,
        stream,
        output: text,
        earlier: Box::new(earlier),
    })
}

fn previous_result(
    root: &Utf8Path,
    retry: &GoRetryCapture,
    case: &str,
    outcome: &CaseOutcome,
) -> GoRunRefusal {
    refuse_retry(GoRetryRefusal::PreviousResult {
        path: root.join(&retry.stream),
        case: case.to_owned(),
        number: retry.number,
        previous: StatusKind::from(outcome.status::<()>()),
    })
}

fn refuse_retry(refusal: GoRetryRefusal) -> GoRunRefusal {
    GoRunRefusal::Retry(Box::new(refusal))
}
