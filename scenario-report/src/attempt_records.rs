//! Saved scenario attempts and their read failures.

use std::ffi::OsString;
use std::fs::File;
use std::io::BufReader;
use std::num::{NonZeroU32, NonZeroUsize};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_run::{AttemptNumber, AttemptOutcome, RecordedStep, ScenarioRecord};
use given_when_then::{JsonDirectoryEntry, json_directory_entries};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::code_frame::FramedPosition;

/// One attempt read from the run's result directory, with the source lines around its panic.
#[derive(Debug, Deserialize, Serialize)]
pub struct SavedAttempt {
    /// The result file's name inside the result directory.
    pub file: Utf8PathBuf,
    #[serde(flatten)]
    pub record: ScenarioRecord<String, FramedPosition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gleam_panics: Vec<GleamPanicObservation>,
    /// The Odin body log, retained here until it can be assigned to an attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub odin_log: Option<String>,
}

/// A Gleam panic a check observed and matched, including both source locations.
#[derive(Debug, Deserialize, Serialize)]
pub struct GleamPanicObservation {
    pub step: RecordedStep,
    pub check: SourcePosition,
    pub file: Utf8PathBuf,
    pub line: NonZeroU32,
    pub message: String,
}

#[derive(Deserialize)]
struct AttemptFile {
    #[serde(flatten)]
    record: ScenarioRecord<String>,
    #[serde(default)]
    gleam_panics: Vec<GleamPanicObservation>,
    #[serde(default)]
    odin_log: Option<String>,
}

/// How a completed scenario attempt exited its native test.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "lowercase")]
pub enum NativeAttemptResult {
    Passed,
    Failed,
}

/// Whether the saved outcome reports failure to its native test runner.
#[must_use]
pub fn native_attempt_result<Position>(outcome: &AttemptOutcome<Position>) -> NativeAttemptResult {
    match outcome {
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_) => NativeAttemptResult::Passed,
        AttemptOutcome::Panicked(_)
        | AttemptOutcome::UnexpectedPass(_)
        | AttemptOutcome::Failed { .. } => NativeAttemptResult::Failed,
    }
}

/// A nonempty sequence of attempts, oldest first and ending with the latest.
#[derive(Debug, Deserialize, Serialize)]
pub struct AttemptSequence<Attempt> {
    pub latest: Attempt,
    pub earlier: Vec<Attempt>,
}

pub(crate) fn attempts_in_order<Attempt>(
    attempts: &AttemptSequence<Attempt>,
) -> impl DoubleEndedIterator<Item = &Attempt> {
    attempts
        .earlier
        .iter()
        .chain(std::iter::once(&attempts.latest))
}

pub(crate) fn map_attempts<Attempt, Evidence>(
    attempts: AttemptSequence<Attempt>,
    mut assign: impl FnMut(Attempt) -> Evidence,
) -> AttemptSequence<Evidence> {
    let earlier = attempts.earlier.into_iter().map(&mut assign).collect();
    let latest = assign(attempts.latest);
    AttemptSequence { latest, earlier }
}

/// Why the available records cannot establish a case's final attempt.
#[derive(Debug, Deserialize, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttemptOrderIssue {
    #[error("{file} records an invalid nextest attempt number {value:?}")]
    InvalidNextestNumber { file: Utf8PathBuf, value: OsString },
    #[error("Rust result {file} contains Go retry attempt number {number}")]
    GoNumberInRustResult {
        file: Utf8PathBuf,
        number: NonZeroUsize,
    },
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
    #[error("{first} and {second} record attempt numbers from different runners")]
    MixedRunners {
        first: Utf8PathBuf,
        second: Utf8PathBuf,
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

pub(super) struct UnorderedCaseAttempts {
    pub(super) attempts: Vec<SavedAttempt>,
    pub(super) issue: AttemptOrderIssue,
}

pub(super) fn order_case_attempts(
    mut attempts: Vec<SavedAttempt>,
) -> Result<Vec<SavedAttempt>, UnorderedCaseAttempts> {
    attempts.sort_by(|left, right| {
        left.record
            .attempt
            .cmp(&right.record.attempt)
            .then_with(|| left.record.completed_at.cmp(&right.record.completed_at))
    });
    match attempt_order_issue(&attempts) {
        Some(issue) => Err(UnorderedCaseAttempts { attempts, issue }),
        None => Ok(attempts),
    }
}

fn attempt_order_issue(attempts: &[SavedAttempt]) -> Option<AttemptOrderIssue> {
    let first = attempts.first()?;
    for (index, current) in attempts.iter().enumerate() {
        let expected = NonZeroUsize::MIN.saturating_add(index);
        if let Some(issue) = attempt_number_issue(first, current, expected) {
            return Some(issue);
        }
    }
    if first.record.attempt == AttemptNumber::Unnumbered {
        return attempts
            .iter()
            .zip(attempts.iter().skip(1))
            .find_map(|(first, second)| {
                let completed_at = first.record.completed_at;
                (completed_at == second.record.completed_at).then(|| {
                    AttemptOrderIssue::EqualCompletionTimes {
                        first: first.file.clone(),
                        second: second.file.clone(),
                        completed_at,
                    }
                })
            });
    }
    None
}

fn attempt_number_issue(
    first: &SavedAttempt,
    current: &SavedAttempt,
    expected: NonZeroUsize,
) -> Option<AttemptOrderIssue> {
    let current_number = readable_number(current);
    let first_number = readable_number(first);
    match (first_number, current_number) {
        (_, Err(issue)) | (Err(issue), Ok(_)) => Some(issue),
        (Ok(Numbering::None), Ok(Numbering::None)) => None,
        (Ok(Numbering::None), Ok(Numbering::Native { .. })) => {
            Some(AttemptOrderIssue::MixedNumbering {
                numbered: current.file.clone(),
                unnumbered: first.file.clone(),
            })
        }
        (Ok(Numbering::Native { .. }), Ok(Numbering::None)) => {
            Some(AttemptOrderIssue::MixedNumbering {
                numbered: first.file.clone(),
                unnumbered: current.file.clone(),
            })
        }
        (
            Ok(Numbering::Native {
                runner: initial, ..
            }),
            Ok(Numbering::Native { runner, number }),
        ) => {
            if initial != runner {
                return Some(AttemptOrderIssue::MixedRunners {
                    first: first.file.clone(),
                    second: current.file.clone(),
                });
            }
            (number != expected).then(|| AttemptOrderIssue::NumberSequence {
                file: current.file.clone(),
                expected,
                observed: number,
            })
        }
    }
}

enum Numbering {
    None,
    Native {
        runner: NumberingRunner,
        number: NonZeroUsize,
    },
}

#[derive(Eq, PartialEq)]
enum NumberingRunner {
    Nextest,
    Gleam,
    Odin,
}

fn readable_number(saved: &SavedAttempt) -> Result<Numbering, AttemptOrderIssue> {
    match &saved.record.attempt {
        AttemptNumber::Unnumbered => Ok(Numbering::None),
        AttemptNumber::Nextest { number } => Ok(Numbering::Native {
            runner: NumberingRunner::Nextest,
            number: *number,
        }),
        AttemptNumber::Gleam { number } => Ok(Numbering::Native {
            runner: NumberingRunner::Gleam,
            number: *number,
        }),
        AttemptNumber::Odin { number } => Ok(Numbering::Native {
            runner: NumberingRunner::Odin,
            number: *number,
        }),
        AttemptNumber::InvalidNextest { value } => Err(AttemptOrderIssue::InvalidNextestNumber {
            file: saved.file.clone(),
            value: value.clone(),
        }),
        AttemptNumber::Go { number } => Err(AttemptOrderIssue::GoNumberInRustResult {
            file: saved.file.clone(),
            number: *number,
        }),
    }
}

/// A part of the result directory that could not be read as an attempt.
///
/// Each error is the reader's message, kept as text so the saved report can be read back.
#[derive(Debug, Deserialize, Serialize, strum::Display, strum::IntoStaticStr)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttemptReadIssue {
    #[strum(serialize = "The results directory could not be opened")]
    Directory {
        directory: Utf8PathBuf,
        error: String,
        elapsed: Duration,
    },
    #[strum(serialize = "An entry in the results directory could not be read")]
    DirectoryEntry {
        directory: Utf8PathBuf,
        error: String,
        elapsed: Duration,
    },
    /// A result file whose name is not UTF-8, kept with its unreadable bytes replaced.
    #[strum(serialize = "A result file has a name that is not UTF-8")]
    FileName {
        directory: Utf8PathBuf,
        name: String,
        elapsed: Duration,
    },
    #[strum(serialize = "The result file could not be opened")]
    OpenFile {
        file: Utf8PathBuf,
        error: String,
        elapsed: Duration,
    },
    #[strum(serialize = "The result file could not be decoded")]
    DecodeFile {
        file: Utf8PathBuf,
        line: usize,
        column: usize,
        error: String,
        elapsed: Duration,
    },
}

pub(super) struct AttemptRecords {
    pub(super) attempts: Vec<SavedAttempt>,
    pub(super) read_issues: Vec<AttemptReadIssue>,
}

impl AttemptRecords {
    /// Reads every attempt in `directory`, framing each panic from its file under
    /// `workspace_root`.
    pub(super) fn read(directory: &Utf8Path, workspace_root: &Utf8Path) -> Self {
        let mut records = Self {
            attempts: Vec::new(),
            read_issues: Vec::new(),
        };
        let started = Instant::now();
        let entries = match json_directory_entries(directory) {
            Ok(entries) => entries,
            Err(error) => {
                records.read_issues.push(AttemptReadIssue::Directory {
                    directory: directory.to_owned(),
                    error: error.to_string(),
                    elapsed: started.elapsed(),
                });
                return records;
            }
        };
        for entry in entries {
            match entry {
                JsonDirectoryEntry::File(name) => {
                    match read_attempt(&directory.join(&name), name, workspace_root) {
                        Ok(attempt) => records.attempts.push(attempt),
                        Err(issue) => records.read_issues.push(issue),
                    }
                }
                JsonDirectoryEntry::Unreadable(error) => {
                    records.read_issues.push(AttemptReadIssue::DirectoryEntry {
                        directory: directory.to_owned(),
                        error: error.to_string(),
                        elapsed: started.elapsed(),
                    });
                }
                JsonDirectoryEntry::NonUtf8Name(name) => {
                    records.read_issues.push(AttemptReadIssue::FileName {
                        directory: directory.to_owned(),
                        name: name.to_string_lossy().into_owned(),
                        elapsed: started.elapsed(),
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
}

fn read_attempt(
    path: &Utf8Path,
    file: Utf8PathBuf,
    workspace_root: &Utf8Path,
) -> Result<SavedAttempt, AttemptReadIssue> {
    let started = Instant::now();
    let input = match File::open(path) {
        Ok(input) => input,
        Err(error) => {
            return Err(AttemptReadIssue::OpenFile {
                file,
                error: error.to_string(),
                elapsed: started.elapsed(),
            });
        }
    };
    match serde_json::from_reader::<_, AttemptFile>(BufReader::new(input)) {
        Ok(AttemptFile {
            record,
            gleam_panics,
            odin_log,
        }) => Ok(SavedAttempt {
            file,
            record: record.map_position(|position| FramedPosition::read(workspace_root, position)),
            gleam_panics,
            odin_log,
        }),
        Err(error) => Err(AttemptReadIssue::DecodeFile {
            file,
            line: error.line(),
            column: error.column(),
            error: error.to_string(),
            elapsed: started.elapsed(),
        }),
    }
}
