//! Source locations and the lines around them, read when reports are joined.

use std::fmt;
use std::fs;
use std::num::{NonZeroU32, NonZeroUsize};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use given_when_then::panic_location::SourcePosition;
use serde::{Deserialize, Serialize};

/// How many lines the frame shows before and after the panic line, where the file has them.
const CONTEXT_LINES: usize = 3;

/// Source evidence from a numeric-column point or a native Go assertion.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FramedPosition {
    Go(GoAssertionFrame),
    Point(FramedPoint),
}

/// The original numeric-column point and source window used by saved reports.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "SavedPoint")]
pub struct FramedPoint {
    #[serde(flatten)]
    pub position: SourcePosition,
    pub read_from: Utf8PathBuf,
    pub frame: CodeFrame,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedPoint {
    file: Utf8PathBuf,
    line: u32,
    column: u32,
    read_from: Utf8PathBuf,
    frame: CodeFrame,
}

impl From<SavedPoint> for FramedPoint {
    fn from(saved: SavedPoint) -> Self {
        Self {
            position: SourcePosition {
                file: saved.file,
                line: saved.line,
                column: saved.column,
            },
            read_from: saved.read_from,
            frame: saved.frame,
        }
    }
}

/// The file and line reported by Go, or the reason that Go has no location.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoAssertionFrame {
    GoLine {
        file: Utf8PathBuf,
        line: NonZeroU32,
        source: GoLineSource,
    },
    GoUnavailable {
        reason: String,
    },
}

/// Whether the Go filename can be resolved to a source file for this run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoLineSource {
    Resolved {
        read_from: Utf8PathBuf,
        frame: CodeFrame,
    },
    Unresolved {
        reason: String,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum GoLocation {
    Source { file: Utf8PathBuf, line: NonZeroU32 },
    Unavailable { reason: String },
}

pub(super) fn frame_go_position(
    location: GoLocation,
    package: &str,
    directory: Option<&Utf8Path>,
) -> FramedPosition {
    FramedPosition::Go(match location {
        GoLocation::Unavailable { reason } => GoAssertionFrame::GoUnavailable { reason },
        GoLocation::Source { file, line } => {
            let content = resolve_go_line(&file, line, package, directory);
            GoAssertionFrame::GoLine {
                file,
                line,
                source: content,
            }
        }
    })
}

fn resolve_go_line(
    file: &Utf8Path,
    line: NonZeroU32,
    package: &str,
    directory: Option<&Utf8Path>,
) -> GoLineSource {
    let read_from = if file.is_absolute() {
        file.to_owned()
    } else {
        let Some(directory) = directory else {
            return GoLineSource::Unresolved {
                reason: "The catalog has no source directory for this native test".to_owned(),
            };
        };
        let Ok(relative) = file.strip_prefix(package) else {
            return GoLineSource::Unresolved {
                reason: format!("The reported path does not identify package {package:?}"),
            };
        };
        let mut parts = relative.components();
        let (Some(Utf8Component::Normal(filename)), None) = (parts.next(), parts.next()) else {
            return GoLineSource::Unresolved {
                reason: "The reported path does not name a file directly in the catalog package"
                    .to_owned(),
            };
        };
        directory.join(filename)
    };
    GoLineSource::Resolved {
        frame: read_code_frame(&read_from, line.get()),
        read_from,
    }
}

impl fmt::Display for FramedPosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Point(point) => point.position.fmt(formatter),
            Self::Go(GoAssertionFrame::GoLine { file, line, .. }) => {
                write!(formatter, "{file}:{line}")
            }
            Self::Go(GoAssertionFrame::GoUnavailable { reason }) => formatter.write_str(reason),
        }
    }
}

/// The lines around a panic, or why the report has none.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodeFrame {
    /// The panic line with up to three lines on each side; `first_line` is the 1-based number
    /// of the first of `lines`.
    Read {
        first_line: NonZeroUsize,
        lines: Vec<String>,
    },
    /// The file could not be read; `error` is the reader's message.
    Unreadable { error: String },
    /// The file has fewer lines than the panic line's number.
    LineOutsideFile { line_count: usize },
}

impl FramedPosition {
    /// Reads the frame of `position` from its file. A relative file is found under
    /// `workspace_root`, where the compiler was run; an absolute one is read as it is.
    pub(crate) fn read(workspace_root: &Utf8Path, position: SourcePosition) -> Self {
        // Joining an absolute path replaces the root, so an absolute file is read as it is.
        let read_from = workspace_root.join(&position.file);
        let frame = read_code_frame(&read_from, position.line);
        Self::Point(FramedPoint {
            position,
            read_from,
            frame,
        })
    }

    /// The numeric-column point, when one was recorded.
    #[must_use]
    pub fn point(&self) -> Option<&FramedPoint> {
        match self {
            Self::Point(point) => Some(point),
            Self::Go(_) => None,
        }
    }

    pub(crate) fn source_line(&self) -> Option<SourceLine<'_>> {
        match self {
            Self::Point(point) => Some(SourceLine {
                file: &point.position.file,
                line: point.position.line,
            }),
            Self::Go(GoAssertionFrame::GoLine { file, line, .. }) => Some(SourceLine {
                file,
                line: line.get(),
            }),
            Self::Go(GoAssertionFrame::GoUnavailable { .. }) => None,
        }
    }
}

pub(crate) struct SourceLine<'file> {
    pub(crate) file: &'file Utf8Path,
    pub(crate) line: u32,
}

pub(crate) fn read_code_frame(file: &Utf8Path, line: u32) -> CodeFrame {
    match fs::read_to_string(file) {
        Ok(source) => CodeFrame::around(&source, line),
        Err(error) => CodeFrame::Unreadable {
            error: error.to_string(),
        },
    }
}

impl CodeFrame {
    fn around(source: &str, line: u32) -> Self {
        let lines: Vec<&str> = source.lines().collect();
        let line_count = lines.len();
        let Some(panic_line) = usize::try_from(line)
            .ok()
            .and_then(NonZeroUsize::new)
            .filter(|panic_line| panic_line.get() <= line_count)
        else {
            return Self::LineOutsideFile { line_count };
        };
        let first_line = NonZeroUsize::new(panic_line.get().saturating_sub(CONTEXT_LINES))
            .unwrap_or(NonZeroUsize::MIN);
        let last_line = panic_line.get().saturating_add(CONTEXT_LINES);
        Self::Read {
            first_line,
            lines: lines
                .into_iter()
                .take(last_line)
                .skip(first_line.get().saturating_sub(1))
                .map(str::to_owned)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::num::NonZeroUsize;
    use std::path::PathBuf;

    use camino::{Utf8Path, Utf8PathBuf};
    use given_when_then::panic_location::SourcePosition;

    use super::{CodeFrame, FramedPosition};

    /// A workspace whose `tests/steps.rs` has ten lines, `line 1` to `line 10`.
    fn workspace() -> (tempfile::TempDir, Utf8PathBuf) {
        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let directory = tempfile::tempdir_in(scratch).expect("A workspace can be created");
        let root = Utf8PathBuf::try_from(directory.path().to_owned())
            .expect("The workspace path is UTF-8");
        fs::create_dir(root.join("tests")).expect("The tests folder can be created");
        let lines: Vec<String> = (1..=10).map(|line| format!("line {line}")).collect();
        fs::write(root.join("tests/steps.rs"), lines.join("\n"))
            .expect("The source file can be written");
        (directory, root)
    }

    fn at(file: impl Into<Utf8PathBuf>, line: u32) -> SourcePosition {
        SourcePosition {
            file: file.into(),
            line,
            column: 5,
        }
    }

    fn read_lines(first_line: usize, lines: &[&str]) -> CodeFrame {
        CodeFrame::Read {
            first_line: NonZeroUsize::new(first_line).expect("Line numbers start at 1"),
            lines: lines.iter().map(|&line| line.to_owned()).collect(),
        }
    }

    #[test]
    fn a_panic_on_the_second_line_shows_the_lines_from_the_top_of_the_file() {
        let (_directory, root) = workspace();

        let framed = FramedPosition::read(&root, at("tests/steps.rs", 2));

        let framed = framed.point().expect("A Rust position includes a column");
        assert_eq!(framed.read_from, root.join("tests/steps.rs"));
        assert_eq!(
            framed.frame,
            read_lines(1, &["line 1", "line 2", "line 3", "line 4", "line 5"])
        );
    }

    #[test]
    fn a_panic_near_the_end_given_as_an_absolute_path_shows_the_lines_to_the_end() {
        let (_directory, root) = workspace();
        let absolute = root.join("tests/steps.rs");

        let framed = FramedPosition::read(Utf8Path::new("/not/the/workspace"), at(&absolute, 9));

        let framed = framed.point().expect("A Rust position includes a column");
        assert_eq!(framed.read_from, absolute);
        assert_eq!(
            framed.frame,
            read_lines(6, &["line 6", "line 7", "line 8", "line 9", "line 10"])
        );
    }

    #[test]
    fn a_panic_line_past_the_end_of_the_file_is_outside_it() {
        let (_directory, root) = workspace();

        let framed = FramedPosition::read(&root, at("tests/steps.rs", 11));

        let framed = framed.point().expect("A Rust position includes a column");
        assert_eq!(framed.frame, CodeFrame::LineOutsideFile { line_count: 10 });
    }
}
