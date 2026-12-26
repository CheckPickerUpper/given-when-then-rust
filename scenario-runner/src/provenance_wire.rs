use std::io;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RunnerExit {
    Code { code: i32 },
    Signal { signal: i32 },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RunObservation<Value, ReadFailure> {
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum UnreadableRunObservation<Value, ReadFailure> {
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

pub(crate) struct RunReadings<Value, ReadFailure> {
    pub(crate) start: Result<Value, ReadFailure>,
    pub(crate) end: Result<Value, ReadFailure>,
}

#[must_use]
pub(crate) fn compare_run_readings<Value: PartialEq, ReadFailure>(
    readings: RunReadings<Value, ReadFailure>,
) -> RunObservation<Value, ReadFailure> {
    let reading = match (readings.start, readings.end) {
        (Ok(start), Ok(end)) if start == end => return RunObservation::Stable { value: start },
        (Ok(start), Ok(end)) => return RunObservation::Changed { start, end },
        (Err(start), Ok(end)) => UnreadableRunObservation::Start { start, end },
        (Ok(start), Err(end)) => UnreadableRunObservation::End { start, end },
        (Err(start), Err(end)) => UnreadableRunObservation::Both { start, end },
    };
    RunObservation::Indeterminate { reading }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SourceProvenance {
    pub(crate) commit: RunObservation<String, GitReadFailure>,
    pub(crate) worktree: RunObservation<WorktreeStatus, GitReadFailure>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct WorktreeStatus {
    pub(crate) entries: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum GitReadFailure {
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invalid_byte_count: Option<usize>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ArtifactDigest {
    pub(crate) id: String,
    pub(crate) path: Utf8PathBuf,
    pub(crate) sha256: RunObservation<String, ArtifactReadFailure>,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ArtifactReadFailure {
    #[error("Cannot open the artifact: {source}")]
    Open {
        #[source]
        source: ObservedIoError,
    },
    #[error("Cannot read the artifact: {source}")]
    Read {
        #[source]
        source: ObservedIoError,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize)]
#[error("{message}")]
pub(crate) struct ObservedIoError {
    pub(crate) category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) os_code: Option<i32>,
    pub(crate) message: String,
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RunProvenance {
    pub(crate) source: SourceProvenance,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) artifacts: Vec<ArtifactDigest>,
}
