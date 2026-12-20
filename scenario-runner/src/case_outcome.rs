use camino::Utf8Path;
use given_when_then::scenario_catalog::{ScenarioRun, ScenarioSteps};
use given_when_then::scenario_run::ScenarioCase;

use crate::attempt_conversion::{convert_case_attempt, convert_unverified_attempt};
use crate::attempt_records::{
    AttemptReadIssue, SavedAttempt, into_attempts_in_order, order_case_attempts,
    unverified_reason_summary,
};
use crate::junit_output::{
    CaseTestEvidence, assign_case_outputs, assign_junit_outputs, incomplete_capture_output,
    latest_junit_output,
};
use crate::run_input_wire::{CaseInputOutcome, FlakyRejection, RerunCommandPart, RerunCommandSpec};
use crate::test_selection::Exclusion;

pub(crate) enum ExclusionKind {
    Ignored,
    Other(&'static str),
}

pub(crate) fn classify_exclusion(exclusion: Exclusion) -> ExclusionKind {
    match exclusion {
        Exclusion::Ignored => ExclusionKind::Ignored,
        Exclusion::NameFilter
        | Exclusion::FilterExpression
        | Exclusion::ScenarioFilter
        | Exclusion::DefaultFilter
        | Exclusion::Partition
        | Exclusion::AlreadyPassed
        | Exclusion::NotBenchmark
        | Exclusion::ListOnly
        | Exclusion::HelpOnly => ExclusionKind::Other(exclusion.into()),
    }
}

pub(crate) fn excluded_outcome(
    exclusion: Exclusion,
    run: &ScenarioRun,
    attempts: Vec<SavedAttempt>,
    steps: &ScenarioSteps,
    runner_name: &str,
) -> CaseInputOutcome {
    let summary_text: &'static str = exclusion.into();
    if !attempts.is_empty() {
        return CaseInputOutcome::Incomplete {
            summary: format!(
                "Saved {} attempt(s) even though the test was excluded ({summary_text}).",
                attempts.len(),
            ),
            earlier_attempts: attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, steps, runner_name))
                .collect(),
            output: None,
            log_path: None,
        };
    }
    let (summary, detail) = match (classify_exclusion(exclusion), run) {
        (ExclusionKind::Ignored, ScenarioRun::Skipped { reason }) => {
            (reason.clone(), Some(summary_text.to_owned()))
        }
        (ExclusionKind::Other(reason_text), ScenarioRun::Skipped { reason }) => (
            reason_text.to_owned(),
            Some(format!("Declared skip: {reason}")),
        ),
        (ExclusionKind::Ignored | ExclusionKind::Other(_), ScenarioRun::Runs) => {
            (summary_text.to_owned(), None)
        }
    };
    CaseInputOutcome::NotRun {
        summary,
        detail,
        authored_skip: false,
        progress: None,
    }
}

pub(crate) fn selected_outcome(
    attempts: Vec<SavedAttempt>,
    read_issues: &[AttemptReadIssue],
    evidence: CaseTestEvidence,
    steps: &ScenarioSteps,
    runner_name: &str,
) -> CaseInputOutcome {
    match (evidence, order_case_attempts(attempts, read_issues)) {
        (CaseTestEvidence::Ordinary { capture }, Ok(sequence)) => {
            let assigned = assign_case_outputs(sequence, capture);
            let wire_attempts = into_attempts_in_order(assigned)
                .map(|recorded| {
                    convert_case_attempt(recorded.saved, recorded.output, steps, runner_name)
                })
                .collect();
            CaseInputOutcome::Ran {
                attempts: wire_attempts,
                flaky_rejection: None,
            }
        }
        (CaseTestEvidence::Ordinary { capture }, Err(unverified)) => CaseInputOutcome::Incomplete {
            summary: unverified_reason_summary(&unverified.reason),
            earlier_attempts: unverified
                .attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, steps, runner_name))
                .collect(),
            output: Some(incomplete_capture_output(capture)),
            log_path: None,
        },
        (
            CaseTestEvidence::RejectedFlaky {
                outputs,
                junit,
                message,
            },
            Ok(sequence),
        ) => {
            let assigned = assign_junit_outputs(&junit, sequence, outputs);
            let wire_attempts = into_attempts_in_order(assigned)
                .map(|recorded| {
                    convert_case_attempt(recorded.saved, recorded.output, steps, runner_name)
                })
                .collect();
            CaseInputOutcome::Ran {
                attempts: wire_attempts,
                flaky_rejection: Some(FlakyRejection {
                    message: flaky_rejection_message(&junit, message),
                }),
            }
        }
        (
            CaseTestEvidence::RejectedFlaky {
                outputs,
                junit,
                message,
            },
            Err(unverified),
        ) => CaseInputOutcome::Incomplete {
            summary: format!(
                "{} Also: {}",
                flaky_rejection_message(&junit, message),
                unverified_reason_summary(&unverified.reason)
            ),
            earlier_attempts: unverified
                .attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, steps, runner_name))
                .collect(),
            output: Some(latest_junit_output(outputs)),
            log_path: None,
        },
    }
}

fn flaky_rejection_message(junit: &Utf8Path, message: Option<String>) -> String {
    match message {
        Some(text) if !text.trim().is_empty() => {
            format!("Nextest rejected this test as flaky ({junit}): {text}")
        }
        Some(_) | None => format!("Nextest rejected this test as flaky ({junit})."),
    }
}

pub(crate) fn rerun_command_spec(case: &ScenarioCase<String>) -> RerunCommandSpec {
    RerunCommandSpec {
        command: vec![
            RerunCommandPart::Literal {
                value: "cargo".to_owned(),
            },
            RerunCommandPart::Literal {
                value: "given-when-then".to_owned(),
            },
            RerunCommandPart::Literal {
                value: "rerun".to_owned(),
            },
            RerunCommandPart::Literal {
                value: "--from".to_owned(),
            },
            RerunCommandPart::ReportJsonPath,
            RerunCommandPart::Literal {
                value: "--case".to_owned(),
            },
            RerunCommandPart::Literal {
                value: case.to_string(),
            },
        ],
        working_directory: None,
    }
}
