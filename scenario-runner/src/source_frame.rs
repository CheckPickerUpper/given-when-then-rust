use std::fmt;
use std::fs;
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

const CONTEXT_LINES: usize = 3;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SourcePosition {
    pub(crate) file: Utf8PathBuf,
    pub(crate) line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) column: Option<usize>,
}

impl fmt::Display for SourcePosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.column {
            Some(column) => write!(formatter, "{}:{}:{column}", self.file, self.line),
            None => write!(formatter, "{}:{}", self.file, self.line),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CodeFrame {
    Read {
        first_line: NonZeroUsize,
        lines: Vec<String>,
    },
    Unreadable {
        error: String,
    },
    LineOutsideFile {
        line_count: usize,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct FramedPosition {
    #[serde(flatten)]
    pub(crate) position: SourcePosition,
    pub(crate) read_from: Utf8PathBuf,
    pub(crate) frame: CodeFrame,
}

impl fmt::Display for FramedPosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.position.fmt(formatter)
    }
}

#[must_use]
pub(crate) fn read_framed_position(
    workspace: &Utf8Path,
    position: SourcePosition,
) -> FramedPosition {
    let read_from = workspace.join(&position.file);
    let frame = read_code_frame(&read_from, position.line);
    FramedPosition {
        position,
        read_from,
        frame,
    }
}

fn read_code_frame(file: &Utf8Path, line: usize) -> CodeFrame {
    match fs::read_to_string(file) {
        Ok(source) => frame_around_line(&source, line),
        Err(error) => CodeFrame::Unreadable {
            error: error.to_string(),
        },
    }
}

fn frame_around_line(source: &str, line: usize) -> CodeFrame {
    let lines: Vec<&str> = source.lines().collect();
    let line_count = lines.len();
    let Some(marked_line) = NonZeroUsize::new(line).filter(|marked| marked.get() <= line_count)
    else {
        return CodeFrame::LineOutsideFile { line_count };
    };
    let first_line = match NonZeroUsize::new(marked_line.get().saturating_sub(CONTEXT_LINES)) {
        Some(first) => first,
        None => NonZeroUsize::MIN,
    };
    let last_line = marked_line.get().saturating_add(CONTEXT_LINES);
    CodeFrame::Read {
        first_line,
        lines: lines
            .into_iter()
            .take(last_line)
            .skip(first_line.get().saturating_sub(1))
            .map(str::to_owned)
            .collect(),
    }
}
