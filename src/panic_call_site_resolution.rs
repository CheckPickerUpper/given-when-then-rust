//! Resolves a panic's caller within the running scenario step.

use std::path::Path;

use backtrace::Backtrace;
use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::panic_location::SourcePosition;
use crate::scenario_run::{ScenarioSource, StepLines, StepProgress};

/// Whether a panic was in the step's statements, called from them, or lacked a known caller.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StepCallSite<Position = SourcePosition> {
    InStep,
    Called(Position),
    NotFound(CallSiteNotFound),
}

impl<Position> StepCallSite<Position> {
    /// The same call site with any saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, mut map: impl FnMut(Position) -> Next) -> StepCallSite<Next> {
        match self {
            Self::InStep => StepCallSite::InStep,
            Self::Called(position) => StepCallSite::Called(map(position)),
            Self::NotFound(reason) => StepCallSite::NotFound(reason),
        }
    }

    /// The call site of evidence whose runner records none, such as a report saved before
    /// native assertions carried one.
    #[must_use]
    pub const fn not_recorded() -> Self {
        Self::NotFound(CallSiteNotFound::NotRecordedByRunner)
    }
}

/// Why no caller in the scenario's step is known.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum CallSiteNotFound {
    #[serde(alias = "native_go_evidence")]
    NotRecordedByRunner,
    StepNotEntered {
        scenario_file: Utf8PathBuf,
        frames: Vec<CapturedFrame>,
    },
    NoMatchingFrame {
        scenario_file: Utf8PathBuf,
        step_lines: StepLines,
        frames: Vec<CapturedFrame>,
    },
}

/// One physical stack frame, with every resolved symbol in innermost-first order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapturedFrame {
    pub symbols: Vec<CapturedSymbol>,
}

/// The source facts the backtrace library reported for one symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapturedSymbol {
    pub file: FrameFact<FrameFile>,
    pub line: FrameFact<u32>,
    pub column: FrameFact<u32>,
}

/// A source fact reported by a backtrace symbol, or absent from that symbol's metadata.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameFact<Value> {
    Known { value: Value },
    NotReported,
}

impl<Value> From<Option<Value>> for FrameFact<Value> {
    fn from(value: Option<Value>) -> Self {
        match value {
            Some(value) => Self::Known { value },
            None => Self::NotReported,
        }
    }
}

/// A native source filename, retaining OS-string bytes when it cannot be represented as UTF-8.
/// `NonUtf8` keeps [`std::ffi::OsStr::as_encoded_bytes`] and a lossy display string.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameFile {
    Utf8 {
        path: Utf8PathBuf,
    },
    NonUtf8 {
        encoded_bytes: Vec<u8>,
        display: String,
    },
}

pub(crate) fn find_step_call_site(
    position: &SourcePosition,
    backtrace: &Backtrace,
    source: ScenarioSource,
    progress: StepProgress,
) -> StepCallSite {
    match progress {
        StepProgress::BeforeGiven => StepCallSite::NotFound(CallSiteNotFound::StepNotEntered {
            scenario_file: source.file.into(),
            frames: captured_frames(backtrace),
        }),
        StepProgress::Entered { lines, .. } if is_in_step(position, source, lines) => {
            StepCallSite::InStep
        }
        StepProgress::Entered { lines, .. } => search_backtrace_for_step(backtrace, source, lines),
    }
}

pub(crate) fn resolve_step_call_site(
    position: &SourcePosition,
    source: ScenarioSource,
    lines: StepLines,
) -> StepCallSite {
    if is_in_step(position, source, lines) {
        return StepCallSite::InStep;
    }
    let backtrace = Backtrace::new();
    search_backtrace_for_step(&backtrace, source, lines)
}

fn is_in_step(position: &SourcePosition, source: ScenarioSource, lines: StepLines) -> bool {
    position.file.as_str() == source.file && (lines.first..=lines.last).contains(&position.line)
}

fn search_backtrace_for_step(
    backtrace: &Backtrace,
    source: ScenarioSource,
    lines: StepLines,
) -> StepCallSite {
    let range = lines.first..=lines.last;
    for frame in backtrace.frames() {
        for symbol in frame.symbols() {
            let (Some(file), Some(line), Some(column)) =
                (symbol.filename(), symbol.lineno(), symbol.colno())
            else {
                continue;
            };
            if file.ends_with(source.file) && range.contains(&line) {
                return StepCallSite::Called(SourcePosition {
                    file: source.file.into(),
                    line,
                    column,
                });
            }
        }
    }
    StepCallSite::NotFound(CallSiteNotFound::NoMatchingFrame {
        scenario_file: source.file.into(),
        step_lines: lines,
        frames: captured_frames(backtrace),
    })
}

fn captured_frames(backtrace: &Backtrace) -> Vec<CapturedFrame> {
    backtrace
        .frames()
        .iter()
        .map(|frame| CapturedFrame {
            symbols: frame
                .symbols()
                .iter()
                .map(|symbol| CapturedSymbol {
                    file: symbol.filename().map(FrameFile::from).into(),
                    line: symbol.lineno().into(),
                    column: symbol.colno().into(),
                })
                .collect(),
        })
        .collect()
}

impl From<&Path> for FrameFile {
    fn from(path: &Path) -> Self {
        match path.to_str() {
            Some(path) => Self::Utf8 { path: path.into() },
            None => Self::NonUtf8 {
                encoded_bytes: path.as_os_str().as_encoded_bytes().to_vec(),
                display: path.display().to_string(),
            },
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::FrameFile;

    #[test]
    fn a_non_utf8_filename_keeps_its_bytes_in_json() {
        let file = FrameFile::from(Path::new(OsStr::from_bytes(b"source-\xff.rs")));
        assert_eq!(
            serde_json::to_value(file).expect("The native filename is JSON"),
            serde_json::json!({
                "kind": "non_utf8",
                "encoded_bytes": [115, 111, 117, 114, 99, 101, 45, 255, 46, 114, 115],
                "display": "source-\u{fffd}.rs",
            })
        );
    }
}
