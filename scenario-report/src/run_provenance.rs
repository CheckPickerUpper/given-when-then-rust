//! The checkout and executable readings taken around a native test run.

use std::io;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::run_facts::RunnerExit;

/// What the two readings established about one input to the run.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunObservation<Value, ReadFailure> {
    NotRecorded,
    Stable {
        value: Value,
    },
    Changed {
        start: Value,
        end: Value,
    },
    Indeterminate {
        reading: UnreadableRunObservation<Value, ReadFailure>,
    },
}

/// Which readings were unavailable, with the result of each reading.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnreadableRunObservation<Value, ReadFailure> {
    Start {
        start: ReadFailure,
        end: Value,
    },
    End {
        start: Value,
        end: ReadFailure,
    },
    Both {
        start: ReadFailure,
        end: ReadFailure,
    },
}

/// Compares readable inputs and retains both results when either input could not be read.
#[must_use]
pub fn compare_run_readings<Value: PartialEq, ReadFailure>(
    start: Result<Value, ReadFailure>,
    end: Result<Value, ReadFailure>,
) -> RunObservation<Value, ReadFailure> {
    let reading = match (start, end) {
        (Ok(start), Ok(end)) if start == end => return RunObservation::Stable { value: start },
        (Ok(start), Ok(end)) => return RunObservation::Changed { start, end },
        (Err(start), Ok(end)) => UnreadableRunObservation::Start { start, end },
        (Ok(start), Err(end)) => UnreadableRunObservation::End { start, end },
        (Err(start), Err(end)) => UnreadableRunObservation::Both { start, end },
    };
    RunObservation::Indeterminate { reading }
}

/// Independently observed checkout facts from before and after the run.
#[derive(Debug, Deserialize, Serialize)]
pub struct SourceProvenance {
    pub commit: RunObservation<String, GitReadFailure>,
    pub worktree: RunObservation<WorktreeStatus, GitReadFailure>,
}

/// Git's porcelain v1 status, including both status columns and paths as Git quoted them.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorktreeStatus {
    pub entries: Vec<String>,
}

/// What prevented a Git command's output from establishing checkout facts.
#[derive(Debug, Deserialize, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GitReadFailure {
    #[error("Cannot start {command}: {source}")]
    Spawn {
        command: String,
        #[source]
        source: ObservedIoError,
    },
    #[error("{command} exited with {exit:?}: {}", .stderr.escape_ascii())]
    Exit {
        command: String,
        exit: RunnerExit,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    #[error("{command} printed non-UTF-8 output at byte {valid_up_to}")]
    NotUtf8 {
        command: String,
        stdout: Vec<u8>,
        valid_up_to: usize,
        invalid_byte_count: Option<usize>,
    },
}

/// One discovered executable, with the SHA-256 of its contents around the test run.
#[derive(Debug, Deserialize, Serialize)]
pub struct BinaryDigest {
    pub id: String,
    pub path: Utf8PathBuf,
    pub sha256: RunObservation<String, BinaryReadFailure>,
}

/// The operation that could not read an executable.
#[derive(Debug, Deserialize, Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BinaryReadFailure {
    #[error("Cannot open the executable: {source}")]
    Open {
        #[source]
        source: ObservedIoError,
    },
    #[error("Cannot read the executable: {source}")]
    Read {
        #[source]
        source: ObservedIoError,
    },
}

/// The serializable facts of an I/O error observed during the run.
#[derive(Debug, Deserialize, Error, Serialize)]
#[error("{message}")]
pub struct ObservedIoError {
    pub category: String,
    pub os_code: Option<i32>,
    pub message: String,
}

impl From<io::Error> for ObservedIoError {
    fn from(error: io::Error) -> Self {
        Self {
            category: format!("{:?}", error.kind()),
            os_code: error.raw_os_error(),
            message: error.to_string(),
        }
    }
}
