use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::AttemptNumber;
use quick_junit::{Report, TestCase, TestCaseStatus, TestRerun, XmlString};
use thiserror::Error;

use crate::attempt_records::{
    AttemptSequence, NativeAttemptResult, SavedAttempt, attempts_in_order, map_attempts,
    native_attempt_result,
};
use crate::run_input_wire::AttemptOutput;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug)]
pub(crate) enum OutputGap {
    CargoTest,
    JunitMissing { expected: Utf8PathBuf },
    JunitUnreadable { path: Utf8PathBuf, message: String },
    NotInJunit { path: Utf8PathBuf },
}

#[derive(Debug)]
pub(crate) enum JunitOutput {
    Captured { stdout: String, stderr: String },
    OneStream { kept: OutputStream, text: String },
    NotKept,
}

#[derive(Debug)]
pub(crate) struct JunitAttemptOutput {
    pub(crate) result: NativeAttemptResult,
    pub(crate) output: JunitOutput,
}

#[derive(Debug)]
pub(crate) enum JunitCaseOutput {
    Completed(AttemptSequence<JunitAttemptOutput>),
    RejectedFlaky {
        attempts: AttemptSequence<JunitAttemptOutput>,
        message: Option<String>,
    },
    Skipped {
        output: JunitOutput,
    },
}

#[derive(Debug, Error)]
pub(crate) enum JunitOutputAssignmentRefusal {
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

#[derive(Debug)]
pub(crate) enum RunOutputs {
    Junit {
        path: Utf8PathBuf,
        tests: BTreeMap<(String, String), JunitCaseOutput>,
    },
    NotCaptured {
        reason: OutputGap,
    },
}

pub(crate) struct CaseOutputLookup<'target> {
    pub(crate) binary: &'target str,
    pub(crate) native_test: &'target str,
}

pub(crate) enum CaseCapture {
    Junit {
        path: Utf8PathBuf,
        capture: JunitCapture,
    },
    NotCaptured {
        reason: OutputGap,
    },
}

pub(crate) enum JunitCapture {
    Completed(AttemptSequence<JunitAttemptOutput>),
    Skipped { output: JunitOutput },
}

pub(crate) enum CaseTestEvidence {
    Ordinary {
        capture: CaseCapture,
    },
    RejectedFlaky {
        outputs: AttemptSequence<JunitAttemptOutput>,
        junit: Utf8PathBuf,
        message: Option<String>,
    },
}

pub(crate) struct RecordedAttempt {
    pub(crate) saved: SavedAttempt,
    pub(crate) output: AttemptOutput,
}

#[must_use]
pub(crate) fn read_junit_outputs(path: &Utf8Path) -> RunOutputs {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return RunOutputs::NotCaptured {
                reason: OutputGap::JunitMissing {
                    expected: path.to_owned(),
                },
            };
        }
        Err(error) => {
            return RunOutputs::NotCaptured {
                reason: OutputGap::JunitUnreadable {
                    path: path.to_owned(),
                    message: error.to_string(),
                },
            };
        }
    };
    let report = match Report::deserialize(BufReader::new(file)) {
        Ok(report) => report,
        Err(error) => {
            return RunOutputs::NotCaptured {
                reason: OutputGap::JunitUnreadable {
                    path: path.to_owned(),
                    message: error.to_string(),
                },
            };
        }
    };
    let mut tests = BTreeMap::new();
    for suite in report.test_suites {
        let binary = suite.name.into_string();
        for case in suite.test_cases {
            let name = case.name.as_str().to_owned();
            let capture = junit_case_output(case);
            tests.insert((binary.clone(), name), capture);
        }
    }
    RunOutputs::Junit {
        path: path.to_owned(),
        tests,
    }
}

pub(crate) fn take_case_evidence(
    outputs: &mut RunOutputs,
    lookup: &CaseOutputLookup<'_>,
) -> CaseTestEvidence {
    match outputs {
        RunOutputs::Junit { path, tests } => {
            match tests.remove(&(lookup.binary.to_owned(), lookup.native_test.to_owned())) {
                Some(JunitCaseOutput::Completed(attempts)) => CaseTestEvidence::Ordinary {
                    capture: CaseCapture::Junit {
                        path: path.clone(),
                        capture: JunitCapture::Completed(attempts),
                    },
                },
                Some(JunitCaseOutput::RejectedFlaky { attempts, message }) => {
                    CaseTestEvidence::RejectedFlaky {
                        outputs: attempts,
                        junit: path.clone(),
                        message,
                    }
                }
                Some(JunitCaseOutput::Skipped { output }) => CaseTestEvidence::Ordinary {
                    capture: CaseCapture::Junit {
                        path: path.clone(),
                        capture: JunitCapture::Skipped { output },
                    },
                },
                None => CaseTestEvidence::Ordinary {
                    capture: CaseCapture::NotCaptured {
                        reason: OutputGap::NotInJunit { path: path.clone() },
                    },
                },
            }
        }
        RunOutputs::NotCaptured { reason } => CaseTestEvidence::Ordinary {
            capture: CaseCapture::NotCaptured {
                reason: reason.clone(),
            },
        },
    }
}

pub(crate) fn assign_case_outputs(
    attempts: AttemptSequence<SavedAttempt>,
    capture: CaseCapture,
) -> AttemptSequence<RecordedAttempt> {
    match capture {
        CaseCapture::NotCaptured { reason } => {
            let message = output_gap_text(&reason);
            map_attempts(attempts, |saved| RecordedAttempt {
                saved,
                output: AttemptOutput::NotCaptured {
                    reason: message.clone(),
                },
            })
        }
        CaseCapture::Junit {
            path,
            capture: JunitCapture::Completed(outputs),
        } => assign_junit_outputs(&path, attempts, outputs),
        CaseCapture::Junit {
            path,
            capture: JunitCapture::Skipped { .. },
        } => {
            let saved_count = attempts.earlier.len() + 1;
            let refusal = JunitOutputAssignmentRefusal::Skipped { saved_count };
            unassigned_attempts(&path, attempts, &refusal)
        }
    }
}

pub(crate) fn assign_junit_outputs(
    path: &Utf8Path,
    attempts: AttemptSequence<SavedAttempt>,
    outputs: AttemptSequence<JunitAttemptOutput>,
) -> AttemptSequence<RecordedAttempt> {
    if let Some(refusal) = junit_assignment_refusal(&attempts, &outputs) {
        return unassigned_attempts(path, attempts, &refusal);
    }
    AttemptSequence {
        latest: RecordedAttempt {
            saved: attempts.latest,
            output: junit_output_to_attempt_output(outputs.latest.output),
        },
        earlier: attempts
            .earlier
            .into_iter()
            .zip(outputs.earlier)
            .map(|(saved, junit)| RecordedAttempt {
                saved,
                output: junit_output_to_attempt_output(junit.output),
            })
            .collect(),
    }
}

pub(crate) fn incomplete_capture_output(capture: CaseCapture) -> AttemptOutput {
    match capture {
        CaseCapture::NotCaptured { reason } => AttemptOutput::NotCaptured {
            reason: output_gap_text(&reason),
        },
        CaseCapture::Junit {
            capture: JunitCapture::Completed(attempts),
            ..
        } => junit_output_to_attempt_output(attempts.latest.output),
        CaseCapture::Junit {
            capture: JunitCapture::Skipped { output },
            ..
        } => junit_output_to_attempt_output(output),
    }
}

pub(crate) fn latest_junit_output(attempts: AttemptSequence<JunitAttemptOutput>) -> AttemptOutput {
    junit_output_to_attempt_output(attempts.latest.output)
}

pub(crate) fn output_gap_text(gap: &OutputGap) -> String {
    match gap {
        OutputGap::CargoTest => {
            "cargo test gives the report no test output; run with nextest to keep it".to_owned()
        }
        OutputGap::JunitMissing { expected } => format!(
            "nextest wrote no JUnit report at {expected}; a JUnit path in the repository's nextest profile takes the place of this run's"
        ),
        OutputGap::JunitUnreadable { path, message } => {
            format!("The JUnit report {path} could not be read: {message}")
        }
        OutputGap::NotInJunit { path } => {
            format!("The JUnit report {path} has no entry for this test")
        }
    }
}

fn unassigned_attempts(
    path: &Utf8Path,
    attempts: AttemptSequence<SavedAttempt>,
    refusal: &JunitOutputAssignmentRefusal,
) -> AttemptSequence<RecordedAttempt> {
    let reason = format!("JUnit output in {path} could not be assigned to attempts: {refusal}");
    map_attempts(attempts, |saved| RecordedAttempt {
        saved,
        output: AttemptOutput::NotCaptured {
            reason: reason.clone(),
        },
    })
}

fn junit_output_to_attempt_output(output: JunitOutput) -> AttemptOutput {
    match output {
        JunitOutput::Captured { stdout, stderr } => AttemptOutput::Captured { stdout, stderr },
        JunitOutput::OneStream {
            kept: OutputStream::Stdout,
            text,
        } => AttemptOutput::Captured {
            stdout: text,
            stderr: String::new(),
        },
        JunitOutput::OneStream {
            kept: OutputStream::Stderr,
            text,
        } => AttemptOutput::Captured {
            stdout: String::new(),
            stderr: text,
        },
        JunitOutput::NotKept => AttemptOutput::NotCaptured {
            reason: "nextest kept no output for this test".to_owned(),
        },
    }
}

fn junit_case_output(case: TestCase) -> JunitCaseOutput {
    let output = junit_streams(JunitStreams {
        stdout: case.system_out,
        stderr: case.system_err,
    });
    match case.status {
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
        output: junit_streams(JunitStreams {
            stdout: rerun.system_out,
            stderr: rerun.system_err,
        }),
    }
}

struct JunitStreams {
    stdout: Option<XmlString>,
    stderr: Option<XmlString>,
}

fn junit_streams(streams: JunitStreams) -> JunitOutput {
    match (streams.stdout, streams.stderr) {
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
    for (index, (saved, junit)) in attempts_in_order(attempts)
        .zip(attempts_in_order(outputs))
        .enumerate()
    {
        match saved.record.attempt {
            AttemptNumber::Unnumbered | AttemptNumber::InvalidNextest { .. } if saved_count > 1 => {
                return Some(JunitOutputAssignmentRefusal::MissingNativeOrder {
                    saved_count,
                    file: saved.file.clone(),
                });
            }
            AttemptNumber::Nextest { .. }
            | AttemptNumber::Unnumbered
            | AttemptNumber::InvalidNextest { .. } => {}
        }
        let saved_result = native_attempt_result(&saved.record.outcome);
        if saved_result != junit.result {
            return Some(JunitOutputAssignmentRefusal::AttemptResult {
                attempt: NonZeroUsize::MIN.saturating_add(index),
                junit: junit.result,
                saved: saved_result,
            });
        }
    }
    None
}
