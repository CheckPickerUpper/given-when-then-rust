//! What each test printed, as nextest keeps it in the JUnit report of the run, and why a run has
//! none.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader};
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptNumber, ScenarioCase};
use quick_junit::{Report, TestCase, TestCaseStatus, TestRerun, XmlString};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::attempt_records::{
    AttemptSequence, NativeAttemptResult, SavedAttempt, attempts_in_order, map_attempts,
    native_attempt_result,
};
use super::run_facts::RunnerExit;
use super::run_report::{RecordedAttempt, RecordedAttempts};

/// What the run has of a case's printed output.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TestOutput {
    /// The Go test stream merges standard output and standard error.
    Merged { text: String },
    /// The runner kept the test's standard output and standard error, either of which can be
    /// empty.
    Captured { stdout: String, stderr: String },
    /// The runner kept one of the test's streams and not the other.
    OneStream { kept: OutputStream, text: String },
    /// The runner lists the test but kept none of its output, as nextest does for a test that
    /// passed.
    NotKept,
    /// The run has no output for the test.
    NotCaptured { reason: OutputGap },
}

/// One of the two streams a test prints to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    #[strum(serialize = "Standard output")]
    Stdout,
    #[strum(serialize = "Standard error")]
    Stderr,
}

/// Why a run has no output for a test.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputGap {
    /// The run used `cargo test`, which saves no test output.
    CargoTest,
    /// nextest wrote no JUnit report where the run asked it to, as when the repository's own
    /// nextest profile sets a JUnit path.
    JunitMissing { expected: Utf8PathBuf },
    /// The JUnit report exists but could not be read.
    JunitUnreadable { path: Utf8PathBuf, message: String },
    /// The JUnit report has no entry for the test.
    NotInJunit { path: Utf8PathBuf },
    /// A Gleam case produced no readable attempt with captured output.
    GleamAttemptMissing,
    /// The Odin process log is kept for the package rather than for each case.
    OdinNativeLog { directory: Utf8PathBuf },
}

/// What one JUnit entry holds of its test's output.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JunitOutput {
    Captured { stdout: String, stderr: String },
    OneStream { kept: OutputStream, text: String },
    NotKept,
}

impl From<JunitOutput> for TestOutput {
    fn from(output: JunitOutput) -> Self {
        match output {
            JunitOutput::Captured { stdout, stderr } => Self::Captured { stdout, stderr },
            JunitOutput::OneStream { kept, text } => Self::OneStream { kept, text },
            JunitOutput::NotKept => Self::NotKept,
        }
    }
}

/// One native test's JUnit entry, including any retry captures.
#[derive(Debug)]
pub struct JunitTestOutput {
    pub binary: String,
    pub test: String,
    pub capture: JunitCaseOutput,
}

/// The execution evidence in JUnit, with the streams ordered by native attempt.
#[derive(Debug)]
pub enum JunitCaseOutput {
    Completed(AttemptSequence<JunitAttemptOutput>),
    RejectedFlaky {
        attempts: AttemptSequence<JunitAttemptOutput>,
        message: Option<String>,
    },
    Skipped {
        output: JunitOutput,
    },
}

/// The completion status and streams of one native attempt in JUnit.
#[derive(Debug, Deserialize, Serialize)]
pub struct JunitAttemptOutput {
    pub result: NativeAttemptResult,
    pub output: JunitOutput,
}

/// Why a case that failed and then passed on a retry still fails the run.
///
/// The JUnit form is the one reports saved before the runner's own policy existed, so neither
/// variant carries a tag.
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FlakyRejection {
    /// Nextest's flaky-test policy, as its JUnit report records the rejection.
    Junit(JunitFlakyRejection),
    /// The runner's own policy, such as `oja-gwt test --flaky-result fail`.
    Policy { policy: FlakyPolicy },
}

/// A runner policy that fails a case which passed only on a retry.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FlakyPolicy {
    FailAfterRetry,
}

/// Nextest's rejection of an eventual pass under its flaky-test policy.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JunitFlakyRejection {
    pub junit: Utf8PathBuf,
    pub message: Option<String>,
}

/// What JUnit reported when its streams could not be assigned to saved attempts.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum JunitCapture {
    Completed(AttemptSequence<JunitAttemptOutput>),
    Skipped { output: JunitOutput },
}

/// The facts that prevented matching JUnit capture to saved attempts.
#[derive(Debug, Deserialize, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JunitOutputAssignmentRefusal {
    #[error("JUnit lists the test as skipped. The saved attempt count is {saved_count}.")]
    Skipped { saved_count: usize },
    #[error("The JUnit attempt count is {junit_count} and the saved count is {saved_count}.")]
    Count {
        junit_count: usize,
        saved_count: usize,
    },
    #[error(
        "Cannot match {saved_count} JUnit attempts by native order because {file} has no usable attempt number."
    )]
    MissingNativeOrder {
        saved_count: usize,
        file: Utf8PathBuf,
    },
    #[error("JUnit says attempt {attempt} {junit}, and the saved test result says it {saved}.")]
    AttemptResult {
        attempt: NonZeroUsize,
        junit: NativeAttemptResult,
        saved: NativeAttemptResult,
    },
}

/// A JUnit capture retained without assigning its streams to the wrong attempt.
#[derive(Debug, Deserialize, Serialize)]
pub struct UnassignedJunitOutput {
    pub path: Utf8PathBuf,
    pub reason: JunitOutputAssignmentRefusal,
    pub capture: JunitCapture,
}

/// The test output of a whole run: every test of its JUnit report, or why it has none.
#[derive(Debug)]
pub enum RunOutputs {
    Junit {
        path: Utf8PathBuf,
        tests: Vec<JunitTestOutput>,
    },
    NotCaptured {
        reason: OutputGap,
    },
    Gleam {
        attempts: BTreeMap<String, GleamAttemptOutput>,
        incomplete: BTreeMap<(String, String), GleamRetryGap>,
    },
    Odin {
        directory: Utf8PathBuf,
        numbers: BTreeMap<Utf8PathBuf, NonZeroUsize>,
        incomplete: BTreeMap<ScenarioCase<String>, OdinRetryGap>,
    },
}

/// The standard output and standard error captured for one Gleam attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GleamAttemptOutput {
    pub stdout: String,
    pub stderr: String,
}

/// A retry and the native evidence available when it wrote no readable attempt.
#[derive(Debug)]
pub struct GleamRetryGap {
    pub attempt: NonZeroUsize,
    pub exit: RunnerExit,
    pub log: Utf8PathBuf,
    pub output: String,
}

/// The native evidence from an Odin retry without one matching readable record.
#[derive(Debug)]
pub struct OdinRetryGap {
    pub attempt: NonZeroUsize,
    pub exit: RunnerExit,
    pub directory: Utf8PathBuf,
    pub log: Utf8PathBuf,
    pub output: String,
    pub issue: OdinRetryIssue,
}

/// Why a retry did not establish the selected case's outcome.
#[derive(Debug, Deserialize, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OdinRetryIssue {
    #[error("no attempt file was written")]
    Missing,
    #[error("more than one attempt was written: {first} and {second}")]
    ExtraAttempt {
        first: Utf8PathBuf,
        second: Utf8PathBuf,
    },
    #[error("an attempt entry could not be read: {message}")]
    UnreadableEntry { message: String },
    #[error("attempt file name {name:?} is not UTF-8")]
    NonUtf8Name { name: OsString },
    #[error("attempt {file} could not be read: {message}")]
    UnreadableFile { file: Utf8PathBuf, message: String },
    #[error("{file} records {observed} instead of the selected case {expected}")]
    DifferentCase {
        file: Utf8PathBuf,
        expected: Box<ScenarioCase<String>>,
        observed: Box<ScenarioCase<String>>,
    },
    #[error("{file} records that the case {saved}, at odds with the native exit")]
    NativeDisagreement {
        file: Utf8PathBuf,
        saved: NativeAttemptResult,
    },
}

/// Reads every test's output from the JUnit report nextest wrote at `path`.
#[must_use]
pub fn read_junit_outputs(path: &Utf8Path) -> RunOutputs {
    let unreadable = |message: String| RunOutputs::NotCaptured {
        reason: OutputGap::JunitUnreadable {
            path: path.to_owned(),
            message,
        },
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return RunOutputs::NotCaptured {
                reason: OutputGap::JunitMissing {
                    expected: path.to_owned(),
                },
            };
        }
        Err(error) => return unreadable(error.to_string()),
    };
    let report = match Report::deserialize(BufReader::new(file)) {
        Ok(report) => report,
        Err(error) => return unreadable(error.to_string()),
    };
    let tests = report
        .test_suites
        .into_iter()
        .flat_map(|suite| {
            let binary = suite.name.into_string();
            suite
                .test_cases
                .into_iter()
                .map(move |case| junit_test_output(&binary, case))
        })
        .collect();
    RunOutputs::Junit {
        path: path.to_owned(),
        tests,
    }
}

/// Nextest keeps the main capture last for an eventual pass and first for a terminal failure.
fn junit_test_output(binary: &str, case: TestCase) -> JunitTestOutput {
    let output = junit_streams(case.system_out, case.system_err);
    let capture = match case.status {
        TestCaseStatus::Success { flaky_runs } => {
            JunitCaseOutput::Completed(junit_passing_attempts(output, flaky_runs))
        }
        TestCaseStatus::NonSuccess {
            ty: Some(kind),
            message,
            reruns,
            ..
        } if kind.as_str() == "flaky failure" => JunitCaseOutput::RejectedFlaky {
            attempts: junit_passing_attempts(output, reruns.runs),
            message: message.map(XmlString::into_string),
        },
        TestCaseStatus::NonSuccess { mut reruns, .. } => {
            let first = JunitAttemptOutput {
                result: NativeAttemptResult::Failed,
                output,
            };
            let attempts = match reruns.runs.pop() {
                Some(last) => AttemptSequence {
                    latest: junit_rerun_output(last),
                    earlier: std::iter::once(first)
                        .chain(reruns.runs.into_iter().map(junit_rerun_output))
                        .collect(),
                },
                None => AttemptSequence {
                    latest: first,
                    earlier: Vec::new(),
                },
            };
            JunitCaseOutput::Completed(attempts)
        }
        TestCaseStatus::Skipped { .. } => JunitCaseOutput::Skipped { output },
    };
    JunitTestOutput {
        binary: binary.to_owned(),
        test: case.name.into_string(),
        capture,
    }
}

fn junit_passing_attempts(
    output: JunitOutput,
    earlier_failures: Vec<TestRerun>,
) -> AttemptSequence<JunitAttemptOutput> {
    AttemptSequence {
        latest: JunitAttemptOutput {
            result: NativeAttemptResult::Passed,
            output,
        },
        earlier: earlier_failures
            .into_iter()
            .map(junit_rerun_output)
            .collect(),
    }
}

fn junit_rerun_output(rerun: TestRerun) -> JunitAttemptOutput {
    JunitAttemptOutput {
        result: NativeAttemptResult::Failed,
        output: junit_streams(rerun.system_out, rerun.system_err),
    }
}

fn junit_streams(stdout: Option<XmlString>, stderr: Option<XmlString>) -> JunitOutput {
    match (stdout, stderr) {
        (Some(stdout), Some(stderr)) => JunitOutput::Captured {
            stdout: stdout.into_string(),
            stderr: stderr.into_string(),
        },
        (Some(stdout), None) => JunitOutput::OneStream {
            kept: OutputStream::Stdout,
            text: stdout.into_string(),
        },
        (None, Some(stderr)) => JunitOutput::OneStream {
            kept: OutputStream::Stderr,
            text: stderr.into_string(),
        },
        (None, None) => JunitOutput::NotKept,
    }
}

/// The run's outputs by binary and test, each taken by the case that ran it.
pub(super) enum CaseOutputs {
    Junit {
        path: Utf8PathBuf,
        tests: BTreeMap<(String, String), JunitCaseOutput>,
    },
    NotCaptured {
        reason: OutputGap,
    },
    Gleam {
        attempts: std::sync::Arc<BTreeMap<String, GleamAttemptOutput>>,
        incomplete: BTreeMap<(String, String), GleamRetryGap>,
    },
    Odin {
        directory: Utf8PathBuf,
        incomplete: BTreeMap<ScenarioCase<String>, OdinRetryGap>,
    },
}

pub(super) enum CaseTestEvidence {
    Ordinary {
        output: CaseCapture,
    },
    RejectedFlaky {
        outputs: AttemptSequence<JunitAttemptOutput>,
        rejection: JunitFlakyRejection,
    },
    IncompleteGleamRetry {
        captures: std::sync::Arc<BTreeMap<String, GleamAttemptOutput>>,
        gap: GleamRetryGap,
    },
    IncompleteOdinRetry {
        directory: Utf8PathBuf,
        gap: OdinRetryGap,
    },
}

/// What JUnit holds for a selected case independently of its saved scenario records.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaseCapture {
    Junit {
        path: Utf8PathBuf,
        capture: JunitCapture,
    },
    NotCaptured {
        reason: OutputGap,
    },
    #[serde(skip)]
    Gleam {
        attempts: std::sync::Arc<BTreeMap<String, GleamAttemptOutput>>,
    },
}

impl CaseCapture {
    pub(super) fn for_incomplete_case(self) -> Self {
        match self {
            Self::Gleam { .. } => Self::NotCaptured {
                reason: OutputGap::GleamAttemptMissing,
            },
            Self::Junit { .. } | Self::NotCaptured { .. } => self,
        }
    }
}

impl From<RunOutputs> for CaseOutputs {
    fn from(outputs: RunOutputs) -> Self {
        match outputs {
            RunOutputs::Junit { path, tests } => Self::Junit {
                path,
                tests: tests
                    .into_iter()
                    .map(|test| ((test.binary, test.test), test.capture))
                    .collect(),
            },
            RunOutputs::NotCaptured { reason } => Self::NotCaptured { reason },
            RunOutputs::Gleam {
                attempts,
                incomplete,
            } => Self::Gleam {
                attempts: attempts.into(),
                incomplete,
            },
            RunOutputs::Odin {
                directory,
                incomplete,
                numbers: _,
            } => Self::Odin {
                directory,
                incomplete,
            },
        }
    }
}

impl CaseOutputs {
    /// The independently recorded case verdict and streams for the selected native test.
    pub(super) fn take(
        &mut self,
        binary: &str,
        test: &str,
        case: &ScenarioCase<String>,
    ) -> CaseTestEvidence {
        match self {
            Self::Junit { path, tests } => {
                match tests.remove(&(binary.to_owned(), test.to_owned())) {
                    Some(JunitCaseOutput::Completed(outputs)) => CaseTestEvidence::Ordinary {
                        output: CaseCapture::Junit {
                            path: path.clone(),
                            capture: JunitCapture::Completed(outputs),
                        },
                    },
                    Some(JunitCaseOutput::RejectedFlaky { attempts, message }) => {
                        CaseTestEvidence::RejectedFlaky {
                            outputs: attempts,
                            rejection: JunitFlakyRejection {
                                junit: path.clone(),
                                message,
                            },
                        }
                    }
                    Some(JunitCaseOutput::Skipped { output }) => CaseTestEvidence::Ordinary {
                        output: CaseCapture::Junit {
                            path: path.clone(),
                            capture: JunitCapture::Skipped { output },
                        },
                    },
                    None => CaseTestEvidence::Ordinary {
                        output: CaseCapture::NotCaptured {
                            reason: OutputGap::NotInJunit { path: path.clone() },
                        },
                    },
                }
            }
            Self::NotCaptured { reason } => CaseTestEvidence::Ordinary {
                output: CaseCapture::NotCaptured {
                    reason: reason.clone(),
                },
            },
            Self::Gleam {
                attempts,
                incomplete,
            } => match incomplete.remove(&(binary.to_owned(), test.to_owned())) {
                Some(gap) => CaseTestEvidence::IncompleteGleamRetry {
                    captures: attempts.clone(),
                    gap,
                },
                None => CaseTestEvidence::Ordinary {
                    output: CaseCapture::Gleam {
                        attempts: attempts.clone(),
                    },
                },
            },
            Self::Odin {
                directory,
                incomplete,
            } => match incomplete.remove(case) {
                Some(gap) => CaseTestEvidence::IncompleteOdinRetry {
                    directory: directory.clone(),
                    gap,
                },
                None => CaseTestEvidence::Ordinary {
                    output: CaseCapture::NotCaptured {
                        reason: OutputGap::OdinNativeLog {
                            directory: directory.clone(),
                        },
                    },
                },
            },
        }
    }
}

pub(super) fn assign_case_outputs(
    attempts: AttemptSequence<SavedAttempt>,
    output: CaseCapture,
) -> RecordedAttempts {
    match output {
        CaseCapture::Gleam { attempts: captures } => {
            RecordedAttempts::Assigned(assign_gleam_outputs(attempts, &captures))
        }
        CaseCapture::NotCaptured { reason } => {
            RecordedAttempts::Assigned(assign_saved_outputs(attempts, &reason))
        }
        CaseCapture::Junit {
            path,
            capture: JunitCapture::Completed(outputs),
        } => assign_junit_outputs(&path, attempts, outputs),
        CaseCapture::Junit {
            path,
            capture: JunitCapture::Skipped { output },
        } => {
            let saved_count = attempts.earlier.len() + 1;
            retain_unassigned_output(
                &path,
                attempts,
                JunitCapture::Skipped { output },
                JunitOutputAssignmentRefusal::Skipped { saved_count },
            )
        }
    }
}

pub(super) fn assign_saved_outputs(
    attempts: AttemptSequence<SavedAttempt>,
    reason: &OutputGap,
) -> AttemptSequence<RecordedAttempt> {
    map_attempts(attempts, |mut saved| {
        if matches!(reason, OutputGap::OdinNativeLog { .. })
            && let Some(text) = saved.odin_log.take()
        {
            return RecordedAttempt {
                saved,
                output: TestOutput::Merged { text },
            };
        }
        RecordedAttempt {
            saved,
            output: TestOutput::NotCaptured {
                reason: reason.clone(),
            },
        }
    })
}

pub(super) fn assign_gleam_outputs(
    attempts: AttemptSequence<SavedAttempt>,
    captures: &BTreeMap<String, GleamAttemptOutput>,
) -> AttemptSequence<RecordedAttempt> {
    map_attempts(attempts, |saved| {
        let output = match saved.file.file_name().and_then(|file| captures.get(file)) {
            Some(streams) => TestOutput::Captured {
                stdout: streams.stdout.clone(),
                stderr: streams.stderr.clone(),
            },
            None => TestOutput::NotCaptured {
                reason: OutputGap::GleamAttemptMissing,
            },
        };
        RecordedAttempt { saved, output }
    })
}

pub(super) fn assign_junit_outputs(
    path: &Utf8Path,
    attempts: AttemptSequence<SavedAttempt>,
    outputs: AttemptSequence<JunitAttemptOutput>,
) -> RecordedAttempts {
    match junit_assignment_refusal(&attempts, &outputs) {
        Some(reason) => {
            retain_unassigned_output(path, attempts, JunitCapture::Completed(outputs), reason)
        }
        None => RecordedAttempts::Assigned(AttemptSequence {
            latest: record_junit_attempt(attempts.latest, outputs.latest),
            earlier: attempts
                .earlier
                .into_iter()
                .zip(outputs.earlier)
                .map(|(saved, junit)| record_junit_attempt(saved, junit))
                .collect(),
        }),
    }
}

fn junit_assignment_refusal(
    attempts: &AttemptSequence<SavedAttempt>,
    outputs: &AttemptSequence<JunitAttemptOutput>,
) -> Option<JunitOutputAssignmentRefusal> {
    let saved_count = attempts.earlier.len() + 1;
    let junit_count = outputs.earlier.len() + 1;
    if saved_count != junit_count {
        return Some(JunitOutputAssignmentRefusal::Count {
            junit_count,
            saved_count,
        });
    }
    attempts_in_order(attempts)
        .zip(attempts_in_order(outputs))
        .enumerate()
        .find_map(|(index, (saved, junit))| {
            match saved.record.attempt {
                AttemptNumber::Go { .. }
                | AttemptNumber::Gleam { .. }
                | AttemptNumber::Odin { .. } => {
                    return Some(JunitOutputAssignmentRefusal::MissingNativeOrder {
                        saved_count,
                        file: saved.file.clone(),
                    });
                }
                AttemptNumber::Unnumbered | AttemptNumber::InvalidNextest { .. }
                    if saved_count > 1 =>
                {
                    return Some(JunitOutputAssignmentRefusal::MissingNativeOrder {
                        saved_count,
                        file: saved.file.clone(),
                    });
                }
                AttemptNumber::Nextest { .. }
                | AttemptNumber::Unnumbered
                | AttemptNumber::InvalidNextest { .. } => {}
            }
            let saved = native_attempt_result(&saved.record.outcome);
            if saved != junit.result {
                return Some(JunitOutputAssignmentRefusal::AttemptResult {
                    attempt: NonZeroUsize::MIN.saturating_add(index),
                    junit: junit.result,
                    saved,
                });
            }
            None
        })
}

fn record_junit_attempt(saved: SavedAttempt, junit: JunitAttemptOutput) -> RecordedAttempt {
    RecordedAttempt {
        saved,
        output: TestOutput::from(junit.output),
    }
}

fn retain_unassigned_output(
    path: &Utf8Path,
    attempts: AttemptSequence<SavedAttempt>,
    capture: JunitCapture,
    reason: JunitOutputAssignmentRefusal,
) -> RecordedAttempts {
    RecordedAttempts::Unassigned {
        attempts,
        capture: Box::new(UnassignedJunitOutput {
            path: path.to_owned(),
            reason,
            capture,
        }),
    }
}
