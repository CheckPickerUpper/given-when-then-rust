use std::ffi::OsString;
use std::fs::File;
use std::io::BufReader;
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptNumber, AttemptOutcome, ScenarioRecord};
use given_when_then::{JsonDirectoryEntry, json_directory_entries};
use jiff::Timestamp;
use thiserror::Error;

#[derive(Debug)]
pub(crate) struct SavedAttempt {
    pub(crate) file: Utf8PathBuf,
    pub(crate) record: ScenarioRecord<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, strum::Display)]
#[strum(serialize_all = "lowercase")]
pub(crate) enum NativeAttemptResult {
    Passed,
    Failed,
}

#[must_use]
pub(crate) fn native_attempt_result<Position>(
    outcome: &AttemptOutcome<Position>,
) -> NativeAttemptResult {
    match outcome {
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_) => NativeAttemptResult::Passed,
        AttemptOutcome::Panicked(_)
        | AttemptOutcome::UnexpectedPass(_)
        | AttemptOutcome::Failed { .. } => NativeAttemptResult::Failed,
    }
}

#[derive(Debug)]
pub(crate) struct AttemptSequence<Attempt> {
    pub(crate) latest: Attempt,
    pub(crate) earlier: Vec<Attempt>,
}

pub(crate) fn attempts_in_order<Attempt>(
    attempts: &AttemptSequence<Attempt>,
) -> impl DoubleEndedIterator<Item = &Attempt> {
    attempts
        .earlier
        .iter()
        .chain(std::iter::once(&attempts.latest))
}

pub(crate) fn into_attempts_in_order<Attempt>(
    attempts: AttemptSequence<Attempt>,
) -> impl Iterator<Item = Attempt> {
    attempts
        .earlier
        .into_iter()
        .chain(std::iter::once(attempts.latest))
}

pub(crate) fn map_attempts<Attempt, Evidence>(
    attempts: AttemptSequence<Attempt>,
    mut assign: impl FnMut(Attempt) -> Evidence,
) -> AttemptSequence<Evidence> {
    let earlier = attempts.earlier.into_iter().map(&mut assign).collect();
    let latest = assign(attempts.latest);
    AttemptSequence { latest, earlier }
}

#[derive(Debug, Error)]
pub(crate) enum AttemptOrderIssue {
    #[error("{file} records an invalid nextest attempt number {value:?}")]
    InvalidNextestNumber { file: Utf8PathBuf, value: OsString },
    #[error("{numbered} has an attempt number, and {unnumbered} does not")]
    MixedNumbering {
        numbered: Utf8PathBuf,
        unnumbered: Utf8PathBuf,
    },
    #[error("{file} records attempt {observed} where attempt {expected} was needed")]
    NumberSequence {
        file: Utf8PathBuf,
        expected: NonZeroUsize,
        observed: NonZeroUsize,
    },
    #[error(
        "{first} and {second} have the same completion time {completed_at} and no attempt numbers"
    )]
    EqualCompletionTimes {
        first: Utf8PathBuf,
        second: Utf8PathBuf,
        completed_at: Timestamp,
    },
}

#[derive(Debug, Error)]
pub(crate) enum AttemptReadIssue {
    #[error("The results directory {directory} could not be opened: {error}")]
    Directory {
        directory: Utf8PathBuf,
        error: String,
    },
    #[error("An entry in the results directory {directory} could not be read: {error}")]
    DirectoryEntry {
        directory: Utf8PathBuf,
        error: String,
    },
    #[error("Result file {name:?} in {directory} has a name that is not UTF-8")]
    FileName {
        directory: Utf8PathBuf,
        name: String,
    },
    #[error("The result file {file} could not be opened: {error}")]
    OpenFile { file: Utf8PathBuf, error: String },
    #[error("The result file {file} could not be decoded at line {line}, column {column}: {error}")]
    DecodeFile {
        file: Utf8PathBuf,
        line: usize,
        column: usize,
        error: String,
    },
}

pub(crate) struct AttemptRecords {
    pub(crate) attempts: Vec<SavedAttempt>,
    pub(crate) read_issues: Vec<AttemptReadIssue>,
}

pub(crate) enum UnverifiedReason {
    UnreadableResults,
    MissingResult,
    AttemptOrder(AttemptOrderIssue),
}

pub(crate) struct UnverifiedCaseAttempts {
    pub(crate) reason: UnverifiedReason,
    pub(crate) attempts: Vec<SavedAttempt>,
}

#[must_use]
pub(crate) fn unverified_reason_summary(reason: &UnverifiedReason) -> String {
    match reason {
        UnverifiedReason::UnreadableResults => "Some saved results could not be read".to_owned(),
        UnverifiedReason::MissingResult => "No result was saved".to_owned(),
        UnverifiedReason::AttemptOrder(issue) => {
            format!("The final attempt could not be determined. {issue}.")
        }
    }
}

pub(crate) fn read_attempt_records(directory: &Utf8Path) -> AttemptRecords {
    let mut records = AttemptRecords {
        attempts: Vec::new(),
        read_issues: Vec::new(),
    };
    let entries = match json_directory_entries(directory) {
        Ok(entries) => entries,
        Err(error) => {
            records.read_issues.push(AttemptReadIssue::Directory {
                directory: directory.to_owned(),
                error: error.to_string(),
            });
            return records;
        }
    };
    for entry in entries {
        match entry {
            JsonDirectoryEntry::File(name) => match read_attempt(&directory.join(&name), name) {
                Ok(attempt) => records.attempts.push(attempt),
                Err(issue) => records.read_issues.push(issue),
            },
            JsonDirectoryEntry::Unreadable(error) => {
                records.read_issues.push(AttemptReadIssue::DirectoryEntry {
                    directory: directory.to_owned(),
                    error: error.to_string(),
                });
            }
            JsonDirectoryEntry::NonUtf8Name(name) => {
                records.read_issues.push(AttemptReadIssue::FileName {
                    directory: directory.to_owned(),
                    name: name.to_string_lossy().into_owned(),
                });
            }
        }
    }
    records.attempts.sort_by(|left, right| {
        left.record
            .completed_at
            .cmp(&right.record.completed_at)
            .then_with(|| left.file.cmp(&right.file))
    });
    records
}

fn read_attempt(path: &Utf8Path, file: Utf8PathBuf) -> Result<SavedAttempt, AttemptReadIssue> {
    let input = match File::open(path) {
        Ok(input) => input,
        Err(error) => {
            return Err(AttemptReadIssue::OpenFile {
                file,
                error: error.to_string(),
            });
        }
    };
    match serde_json::from_reader::<_, ScenarioRecord<String>>(BufReader::new(input)) {
        Ok(record) => Ok(SavedAttempt { file, record }),
        Err(error) => Err(AttemptReadIssue::DecodeFile {
            file,
            line: error.line(),
            column: error.column(),
            error: error.to_string(),
        }),
    }
}

pub(crate) fn order_case_attempts(
    mut attempts: Vec<SavedAttempt>,
    read_issues: &[AttemptReadIssue],
) -> Result<AttemptSequence<SavedAttempt>, UnverifiedCaseAttempts> {
    if !read_issues.is_empty() {
        return Err(UnverifiedCaseAttempts {
            reason: UnverifiedReason::UnreadableResults,
            attempts,
        });
    }
    attempts.sort_by(|left, right| {
        left.record
            .attempt
            .cmp(&right.record.attempt)
            .then_with(|| left.record.completed_at.cmp(&right.record.completed_at))
    });
    if let Some(issue) = attempt_order_issue(&attempts) {
        return Err(UnverifiedCaseAttempts {
            reason: UnverifiedReason::AttemptOrder(issue),
            attempts,
        });
    }
    let Some(latest) = attempts.pop() else {
        return Err(UnverifiedCaseAttempts {
            reason: UnverifiedReason::MissingResult,
            attempts,
        });
    };
    Ok(AttemptSequence {
        latest,
        earlier: attempts,
    })
}

fn attempt_order_issue(attempts: &[SavedAttempt]) -> Option<AttemptOrderIssue> {
    let first = attempts.first()?;
    for (index, current) in attempts.iter().enumerate() {
        let expected = NonZeroUsize::MIN.saturating_add(index);
        let comparison = AttemptComparison {
            first,
            current,
            expected,
        };
        if let Some(issue) = attempt_number_issue(&comparison) {
            return Some(issue);
        }
    }
    match first.record.attempt {
        AttemptNumber::Unnumbered => equal_completion_time_issue(attempts),
        AttemptNumber::Nextest { .. } | AttemptNumber::InvalidNextest { .. } => None,
    }
}

fn equal_completion_time_issue(attempts: &[SavedAttempt]) -> Option<AttemptOrderIssue> {
    for (first, second) in attempts.iter().zip(attempts.iter().skip(1)) {
        let completed_at = first.record.completed_at;
        if completed_at == second.record.completed_at {
            return Some(AttemptOrderIssue::EqualCompletionTimes {
                first: first.file.clone(),
                second: second.file.clone(),
                completed_at,
            });
        }
    }
    None
}

enum Numbering {
    None,
    Nextest { number: NonZeroUsize },
}

struct AttemptComparison<'attempt> {
    first: &'attempt SavedAttempt,
    current: &'attempt SavedAttempt,
    expected: NonZeroUsize,
}

fn attempt_number_issue(comparison: &AttemptComparison<'_>) -> Option<AttemptOrderIssue> {
    let first_number = readable_number(comparison.first);
    let current_number = readable_number(comparison.current);
    match (first_number, current_number) {
        (_, Err(issue)) | (Err(issue), Ok(_)) => Some(issue),
        (Ok(Numbering::None), Ok(Numbering::None)) => None,
        (Ok(Numbering::None), Ok(Numbering::Nextest { .. })) => {
            Some(AttemptOrderIssue::MixedNumbering {
                numbered: comparison.current.file.clone(),
                unnumbered: comparison.first.file.clone(),
            })
        }
        (Ok(Numbering::Nextest { .. }), Ok(Numbering::None)) => {
            Some(AttemptOrderIssue::MixedNumbering {
                numbered: comparison.first.file.clone(),
                unnumbered: comparison.current.file.clone(),
            })
        }
        (Ok(Numbering::Nextest { .. }), Ok(Numbering::Nextest { number })) => {
            if number != comparison.expected {
                return Some(AttemptOrderIssue::NumberSequence {
                    file: comparison.current.file.clone(),
                    expected: comparison.expected,
                    observed: number,
                });
            }
            None
        }
    }
}

fn readable_number(saved: &SavedAttempt) -> Result<Numbering, AttemptOrderIssue> {
    match &saved.record.attempt {
        AttemptNumber::Unnumbered => Ok(Numbering::None),
        AttemptNumber::Nextest { number } => Ok(Numbering::Nextest { number: *number }),
        AttemptNumber::InvalidNextest { value } => Err(AttemptOrderIssue::InvalidNextestNumber {
            file: saved.file.clone(),
            value: value.clone(),
        }),
    }
}
