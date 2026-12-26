use camino::Utf8Path;
use given_when_then::scenario_catalog::ScenarioRun;
use given_when_then::scenario_run::ScenarioCase;

use crate::attempt_conversion::{AttemptContext, convert_case_attempt, convert_unverified_attempt};
use crate::attempt_records::{
    AttemptReadIssue, AttemptSequence, SavedAttempt, map_attempts, order_case_attempts,
    unverified_reason_summary,
};
use crate::junit_output::{
    CaseTestEvidence, RecordedAttempt, assign_case_outputs, assign_junit_outputs,
    incomplete_capture_output, latest_junit_output,
};
use crate::report_text::shell_command_line;
use crate::report_wire::{
    FlakyRejection, ReportAttemptSequence, ReportCaseOutcome, ReportRerunCommand,
};
use crate::test_selection::Exclusion;

enum ExclusionKind {
    Ignored,
    Other(&'static str),
}

fn classify_exclusion(exclusion: Exclusion) -> ExclusionKind {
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
    context: AttemptContext<'_>,
) -> ReportCaseOutcome {
    let summary_text: &'static str = exclusion.into();
    if !attempts.is_empty() {
        return ReportCaseOutcome::Incomplete {
            summary: format!(
                "Saved {} attempt(s) even though the test was excluded ({summary_text}).",
                attempts.len(),
            ),
            earlier_attempts: attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, context))
                .collect(),
            output: None,
            log_path: None,
            trace: None,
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
    ReportCaseOutcome::NotRun {
        summary,
        detail,
        authored_skip: false,
        progress: None,
    }
}

pub(crate) fn selected_outcome(
    attempts: Vec<SavedAttempt>,
    read_issues: &[AttemptReadIssue],
    evidence: CaseTestEvidence<'_>,
    context: AttemptContext<'_>,
) -> ReportCaseOutcome {
    match (evidence, order_case_attempts(attempts, read_issues)) {
        (CaseTestEvidence::Ordinary { capture }, Ok(sequence)) => {
            let assigned = assign_case_outputs(sequence, capture);
            ReportCaseOutcome::Ran {
                attempts: Box::new(convert_attempt_sequence(assigned, context)),
                flaky_rejection: None,
            }
        }
        (CaseTestEvidence::Ordinary { capture }, Err(unverified)) => {
            ReportCaseOutcome::Incomplete {
                summary: unverified_reason_summary(&unverified.reason),
                earlier_attempts: unverified
                    .attempts
                    .into_iter()
                    .map(|attempt| convert_unverified_attempt(attempt, context))
                    .collect(),
                output: Some(incomplete_capture_output(capture)),
                log_path: None,
                trace: None,
            }
        }
        (
            CaseTestEvidence::RejectedFlaky {
                outputs,
                junit,
                message,
            },
            Ok(sequence),
        ) => {
            let assigned = assign_junit_outputs(junit, sequence, outputs);
            ReportCaseOutcome::Ran {
                attempts: Box::new(convert_attempt_sequence(assigned, context)),
                flaky_rejection: Some(FlakyRejection {
                    message: flaky_rejection_message(junit, message),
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
        ) => ReportCaseOutcome::Incomplete {
            summary: format!(
                "{} Also: {}",
                flaky_rejection_message(junit, message),
                unverified_reason_summary(&unverified.reason)
            ),
            earlier_attempts: unverified
                .attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, context))
                .collect(),
            output: Some(latest_junit_output(outputs)),
            log_path: None,
            trace: None,
        },
    }
}

fn convert_attempt_sequence(
    assigned: AttemptSequence<RecordedAttempt>,
    context: AttemptContext<'_>,
) -> ReportAttemptSequence {
    let converted = map_attempts(assigned, |recorded| {
        convert_case_attempt(recorded.saved, recorded.output, context)
    });
    ReportAttemptSequence {
        earlier: converted.earlier,
        latest: converted.latest,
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

#[must_use]
pub(crate) fn resolve_rerun_command(
    case: &ScenarioCase<String>,
    report_json_path: &Utf8Path,
) -> ReportRerunCommand {
    let case_address = case.to_string();
    let words = [
        "cargo",
        "given-when-then",
        "rerun",
        "--from",
        report_json_path.as_str(),
        "--case",
        case_address.as_str(),
    ];
    match shell_command_line(words) {
        Ok(command) => ReportRerunCommand::Ready {
            command,
            working_directory: None,
        },
        Err(refusal) => ReportRerunCommand::Unavailable {
            reason: format!("Cannot quote the rerun command for {case_address}: {refusal}"),
        },
    }
}
