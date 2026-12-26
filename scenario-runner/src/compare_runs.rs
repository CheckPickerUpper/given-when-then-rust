use std::borrow::Cow;
use std::collections::{HashMap, hash_map::Entry};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use camino::{Utf8Path, Utf8PathBuf};
use jiff::Timestamp;
use thiserror::Error;

use crate::comparison_types::{
    COMPARISON_SCHEMA_VERSION, CaseDeclaration, CaseDeclarationBody, CasePresence, ComparedCase,
    ComparedEntry, ComparedEvidence, ComparisonSide, DeclarationChange, DuplicateComparisonCase,
    ExampleDeclaration, MatchedCase, MatcherEvidence, OutcomeDetail, RecordedCase, RunComparison,
    StatusChange, empty_compared_evidence,
};
use crate::report_queries::{
    CaseFailure, CasePass, CaseSection, CaseStatus, LocatedCase, LocatedCaseKind, StatusKind,
    WrittenCase, case_steps, located_case_address, located_case_status, place_location,
    report_located_cases, status_kind,
};
use crate::report_shell::{ShellRenderRefusal, render_comparison_html};
use crate::report_wire::{
    AssertionFailure, AssertionFailureKind, AttemptFailure, AttemptOutput, CaseAttempt,
    ReportCaseAddress, RunReport, WireStepRef,
};
use crate::run_directory::{CreateDirectoryRefusal, temporary_report_directory};
use crate::saved_report_read::{SavedReportReadRefusal, read_run_report};
use crate::source_frame::FramedPosition;

pub(crate) struct CompareRequest {
    pub(crate) previous: Utf8PathBuf,
    pub(crate) current: Utf8PathBuf,
    pub(crate) report_dir: Option<Utf8PathBuf>,
}

pub(crate) struct ComparisonFiles {
    pub(crate) html: Utf8PathBuf,
    pub(crate) json: Utf8PathBuf,
}

#[derive(Debug, Error)]
pub(crate) enum CompareRefusal {
    #[error("Cannot use the {side} input: {source}")]
    Read {
        side: ComparisonSide,
        #[source]
        source: SavedReportReadRefusal,
    },
    #[error("{path}: {source}")]
    Duplicate {
        path: Utf8PathBuf,
        #[source]
        source: DuplicateComparisonCase,
    },
    #[error(transparent)]
    CreateDirectory(#[from] CreateDirectoryRefusal),
    #[error("The comparison directory {path:?} has a name that is not UTF-8")]
    DirectoryName { path: PathBuf },
    #[error(transparent)]
    Render(#[from] ShellRenderRefusal),
    #[error("Cannot write {path}: {source}")]
    Write {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot encode {path}: {source}")]
    EncodeJson {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Clone, Copy)]
struct RunReportPair<'report> {
    previous: &'report RunReport,
    current: &'report RunReport,
}

#[derive(Clone, Copy)]
struct StatusPair {
    previous: StatusKind,
    current: StatusKind,
}

pub(crate) fn compare_saved_runs(
    request: &CompareRequest,
    now: Timestamp,
) -> Result<ComparisonFiles, CompareRefusal> {
    let previous = read_run_report(&request.previous).map_err(|source| CompareRefusal::Read {
        side: ComparisonSide::Previous,
        source,
    })?;
    let current = read_run_report(&request.current).map_err(|source| CompareRefusal::Read {
        side: ComparisonSide::Current,
        source,
    })?;
    let comparison = compare_run_reports(RunReportPair {
        previous: &previous,
        current: &current,
    })
    .map_err(|source| {
        let path = match source.side {
            ComparisonSide::Previous => &request.previous,
            ComparisonSide::Current => &request.current,
        };
        CompareRefusal::Duplicate {
            path: path.clone(),
            source,
        }
    })?;

    let html = render_comparison_html(&comparison)?;
    let parent = comparison_parent_directory(request, &current.run.id)?;
    let directory = temporary_report_directory(&parent, "compare", now)?;
    let Some(root) = Utf8Path::from_path(directory.path()) else {
        return Err(CompareRefusal::DirectoryName {
            path: directory.path().to_owned(),
        });
    };

    let html_path = root.join("report.html");
    write_comparison_file(&html_path, |file| {
        file.write_all(html.as_bytes())
            .map_err(|source| CompareRefusal::Write {
                path: html_path.clone(),
                source,
            })
    })?;
    let json_path = root.join("comparison.json");
    write_comparison_file(&json_path, |file| {
        serde_json::to_writer_pretty(file, &comparison).map_err(|source| {
            CompareRefusal::EncodeJson {
                path: json_path.clone(),
                source,
            }
        })
    })?;
    drop(directory.keep());
    Ok(ComparisonFiles {
        html: html_path,
        json: json_path,
    })
}

fn compare_run_reports<'report>(
    reports: RunReportPair<'report>,
) -> Result<RunComparison<'report>, DuplicateComparisonCase> {
    let previous_cases = report_located_cases(reports.previous);
    let current_cases = report_located_cases(reports.current);
    let previous_index = index_cases(&previous_cases, ComparisonSide::Previous)?;
    let current_index = index_cases(&current_cases, ComparisonSide::Current)?;
    let mut cases: Vec<ComparedCase<'report>> = current_cases
        .iter()
        .map(|located| {
            let identity = located_case_address(located);
            let current_recorded = recorded_case(located);
            let presence = match previous_index.get(&identity) {
                Some(previous_entry) => {
                    let previous_recorded = recorded_case(previous_entry.located);
                    let status_change = compare_status(StatusPair {
                        previous: previous_recorded.status,
                        current: current_recorded.status,
                    });
                    let declaration_change = compare_declarations(DeclarationPair {
                        previous: &previous_recorded.declaration,
                        current: &current_recorded.declaration,
                    });
                    CasePresence::Matched(Box::new(MatchedCase {
                        previous: previous_recorded,
                        current: current_recorded,
                        status_change,
                        declaration_change,
                    }))
                }
                None => CasePresence::Added {
                    current: current_recorded,
                },
            };
            ComparedCase { identity, presence }
        })
        .collect();
    cases.extend(previous_cases.iter().filter_map(|located| {
        let identity = located_case_address(located);
        if current_index.contains_key(&identity) {
            return None;
        }
        Some(ComparedCase {
            identity,
            presence: CasePresence::Removed {
                previous: recorded_case(located),
            },
        })
    }));
    Ok(RunComparison {
        schema_version: COMPARISON_SCHEMA_VERSION,
        previous: (&reports.previous.run).into(),
        current: (&reports.current.run).into(),
        cases,
    })
}

struct IndexedCase<'cases, 'report> {
    number: usize,
    located: &'cases LocatedCase<'report>,
}

fn index_cases<'cases, 'report>(
    cases: &'cases [LocatedCase<'report>],
    side: ComparisonSide,
) -> Result<HashMap<ReportCaseAddress, IndexedCase<'cases, 'report>>, DuplicateComparisonCase> {
    let mut indexed = HashMap::with_capacity(cases.len());
    for (index, located) in cases.iter().enumerate() {
        let identity = located_case_address(located);
        let entry = IndexedCase {
            number: index + 1,
            located,
        };
        match indexed.entry(identity.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            Entry::Occupied(slot) => {
                return Err(DuplicateComparisonCase {
                    side,
                    identity,
                    first: Box::new(ComparedEntry {
                        number: slot.get().number,
                        location: place_location(&slot.get().located.place),
                    }),
                    second: Box::new(ComparedEntry {
                        number: entry.number,
                        location: place_location(&entry.located.place),
                    }),
                });
            }
        }
    }
    Ok(indexed)
}

fn recorded_case<'report>(located: &LocatedCase<'report>) -> RecordedCase<'report> {
    let status = located_case_status(located);
    let (body, detail, evidence) = match located.case {
        LocatedCaseKind::ToDo => (
            CaseDeclarationBody::ToDo,
            OutcomeDetail::NoDetail {},
            empty_compared_evidence(),
        ),
        LocatedCaseKind::Written { written, case } => {
            let concrete = case_steps(written, case);
            let example = match case {
                WrittenCase::Single { .. } => None,
                WrittenCase::Example { example } => Some(ExampleDeclaration {
                    steps: concrete,
                    values: example.values.as_ref(),
                }),
            };
            let outcome = compared_outcome(&status);
            (
                CaseDeclarationBody::Written {
                    steps: &written.steps,
                    example,
                },
                outcome.detail,
                outcome.evidence,
            )
        }
    };
    let rule = match located.place.section {
        CaseSection::Feature => None,
        CaseSection::Rule { name } => Some(name),
    };
    RecordedCase {
        declaration: CaseDeclaration {
            feature: located.place.feature,
            rule,
            scenario: &located.place.scenario.sentence,
            body,
        },
        status: status_kind(&status),
        detail,
        evidence,
    }
}

struct ComparedOutcome<'report> {
    detail: OutcomeDetail<'report>,
    evidence: ComparedEvidence<'report>,
}

fn comparison_parent_directory(
    request: &CompareRequest,
    run_id: &str,
) -> Result<Utf8PathBuf, CreateDirectoryRefusal> {
    let Some(directory) = request.report_dir.as_deref() else {
        let current_path =
            camino::absolute_utf8(&request.current).map_err(|source| CreateDirectoryRefusal {
                directory: request.current.clone(),
                source,
            })?;
        return Ok(beside_run(&current_path, run_id).to_owned());
    };
    camino::absolute_utf8(directory).map_err(|source| CreateDirectoryRefusal {
        directory: directory.to_owned(),
        source,
    })
}

fn compared_outcome<'report>(status: &CaseStatus<'report>) -> ComparedOutcome<'report> {
    match status {
        CaseStatus::Failed {
            failure: CaseFailure::Attempt { attempt, failure },
        } => compare_attempt_failure(attempt, failure),
        CaseStatus::Failed {
            failure: CaseFailure::RejectedFlaky { rejection },
        } => ComparedOutcome {
            detail: OutcomeDetail::Reason {
                reason: Cow::Borrowed(rejection.message.as_str()),
            },
            evidence: empty_compared_evidence(),
        },
        CaseStatus::NotYetProven {
            step,
            assertion,
            because,
        } => ComparedOutcome {
            detail: OutcomeDetail::Matcher {
                expectation: MatcherEvidence::ExpectedFailure {
                    step: *step,
                    assertion,
                    because: *because,
                },
            },
            evidence: empty_compared_evidence(),
        },
        CaseStatus::UnexpectedPass {
            step,
            assertion,
            because,
        } => ComparedOutcome {
            detail: OutcomeDetail::Matcher {
                expectation: MatcherEvidence::UnexpectedPass {
                    step: *step,
                    assertion,
                    because: *because,
                },
            },
            evidence: empty_compared_evidence(),
        },
        CaseStatus::Incomplete {
            summary,
            output,
            trace,
        } => ComparedOutcome {
            detail: OutcomeDetail::Reason {
                reason: Cow::Borrowed(summary),
            },
            evidence: ComparedEvidence {
                assertions: &[],
                output: output.and_then(merged_output),
                trace: *trace,
            },
        },
        CaseStatus::NotRun { summary } => ComparedOutcome {
            detail: OutcomeDetail::Reason {
                reason: Cow::Borrowed(summary),
            },
            evidence: empty_compared_evidence(),
        },
        CaseStatus::Passed {
            pass: CasePass::Recovered { failed_attempts },
        } => ComparedOutcome {
            detail: OutcomeDetail::Reason {
                reason: match failed_attempts.get() {
                    1 => Cow::Borrowed("Failed once · passed on retry"),
                    count => Cow::Owned(format!("Failed {count} times · passed on retry")),
                },
            },
            evidence: empty_compared_evidence(),
        },
        CaseStatus::Passed {
            pass: CasePass::NoEarlierFailure,
        }
        | CaseStatus::ToDo => ComparedOutcome {
            detail: OutcomeDetail::NoDetail {},
            evidence: empty_compared_evidence(),
        },
    }
}

fn compare_attempt_failure<'report>(
    attempt: &'report CaseAttempt,
    failure: &'report AttemptFailure,
) -> ComparedOutcome<'report> {
    match failure {
        AttemptFailure::Assertions {
            step,
            declaration,
            assertions,
        } => compare_assertion_failure(*step, declaration.as_ref(), assertions, &attempt.output),
        AttemptFailure::Panic { step, message, .. } => ComparedOutcome {
            detail: OutcomeDetail::Panic {
                panic_step: *step,
                message: message.as_str(),
            },
            evidence: empty_compared_evidence(),
        },
        AttemptFailure::Interrupted {
            step,
            summary,
            trace,
        } => ComparedOutcome {
            detail: OutcomeDetail::Interrupted {
                interrupted_step: *step,
                reason: Cow::Borrowed(summary.as_str()),
            },
            evidence: ComparedEvidence {
                assertions: &[],
                output: merged_output(&attempt.output),
                trace: trace.as_ref(),
            },
        },
        AttemptFailure::UnknownStep { summary } => ComparedOutcome {
            detail: OutcomeDetail::Reason {
                reason: Cow::Borrowed(summary.as_str()),
            },
            evidence: empty_compared_evidence(),
        },
    }
}

fn compare_assertion_failure<'report>(
    step: WireStepRef,
    declaration: Option<&'report FramedPosition>,
    assertions: &'report [AssertionFailure],
    output: &'report AttemptOutput,
) -> ComparedOutcome<'report> {
    let output = merged_output(output);
    if let [single] = assertions {
        match &single.kind {
            AssertionFailureKind::Mismatch => {
                return ComparedOutcome {
                    detail: OutcomeDetail::Matcher {
                        expectation: MatcherEvidence::Mismatch {
                            step,
                            assertion: single,
                        },
                    },
                    evidence: ComparedEvidence {
                        assertions: &[],
                        output,
                        trace: None,
                    },
                };
            }
            AssertionFailureKind::Refused { reason } => {
                return ComparedOutcome {
                    detail: OutcomeDetail::Matcher {
                        expectation: MatcherEvidence::Refused {
                            step,
                            assertion: single,
                            reason: reason.as_str(),
                        },
                    },
                    evidence: ComparedEvidence {
                        assertions: &[],
                        output,
                        trace: None,
                    },
                };
            }
            AssertionFailureKind::UnconfirmedMark { .. } => {}
        }
    }
    ComparedOutcome {
        detail: OutcomeDetail::StepFailure {
            failed_step: step,
            step_declaration: declaration.map(|framed| &framed.position),
        },
        evidence: ComparedEvidence {
            assertions,
            output,
            trace: None,
        },
    }
}

fn merged_output(output: &AttemptOutput) -> Option<&str> {
    match output {
        AttemptOutput::Merged { text } if !text.is_empty() => Some(text.as_str()),
        AttemptOutput::Merged { .. }
        | AttemptOutput::Captured { .. }
        | AttemptOutput::NotCaptured { .. } => None,
    }
}

fn compare_status(statuses: StatusPair) -> StatusChange {
    if statuses.previous == statuses.current {
        return StatusChange::Unchanged;
    }
    match (statuses.previous, statuses.current) {
        (
            StatusKind::Passed,
            StatusKind::Failed | StatusKind::UnexpectedPass | StatusKind::Incomplete,
        ) => StatusChange::Regression,
        (StatusKind::Failed | StatusKind::NotYetProven, StatusKind::Passed) => {
            StatusChange::NewlyPassing
        }
        (
            StatusKind::Passed,
            StatusKind::NotYetProven | StatusKind::Passed | StatusKind::NotRun | StatusKind::ToDo,
        )
        | (
            StatusKind::Failed | StatusKind::NotYetProven,
            StatusKind::Failed
            | StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotYetProven
            | StatusKind::NotRun
            | StatusKind::ToDo,
        )
        | (
            StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotRun
            | StatusKind::ToDo,
            StatusKind::Failed
            | StatusKind::UnexpectedPass
            | StatusKind::Incomplete
            | StatusKind::NotYetProven
            | StatusKind::Passed
            | StatusKind::NotRun
            | StatusKind::ToDo,
        ) => StatusChange::Changed,
    }
}

#[derive(Clone, Copy)]
struct DeclarationPair<'case, 'report> {
    previous: &'case CaseDeclaration<'report>,
    current: &'case CaseDeclaration<'report>,
}

fn compare_declarations(declarations: DeclarationPair<'_, '_>) -> DeclarationChange {
    if declarations.previous == declarations.current {
        return DeclarationChange::Unchanged;
    }
    DeclarationChange::Changed
}

fn beside_run<'path>(report: &'path Utf8Path, id: &str) -> &'path Utf8Path {
    let Some(parent) = report.parent() else {
        return Utf8Path::new(".");
    };
    if parent.file_name() == Some(id) {
        return match parent.parent().filter(|path| !path.as_str().is_empty()) {
            Some(grandparent) => grandparent,
            None => Utf8Path::new("."),
        };
    }
    if parent.as_str().is_empty() {
        return Utf8Path::new(".");
    }
    parent
}

fn write_comparison_file(
    path: &Utf8Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), CompareRefusal>,
) -> Result<(), CompareRefusal> {
    let refusal = |source| CompareRefusal::Write {
        path: path.to_owned(),
        source,
    };
    let mut file = BufWriter::new(File::create_new(path).map_err(refusal)?);
    write(&mut file)?;
    file.flush().map_err(refusal)
}
