//! Read `line-map.json`, which `oja-gwt test` writes after a run: for each compiled file the run
//! names, every call on a compiled line paired with the TypeScript line and column that wrote it,
//! or why that file could not be paired. roblox-ts writes no source maps, so this is the only way
//! from a Luau line to the TypeScript a reader wrote.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::panic_location::SourcePosition;
use serde::Deserialize;

/// The pairing `oja-gwt test` recorded.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LineMapFile {
    pub(super) schema_version: u64,
    files: Vec<CompiledFile>,
}

/// One compiled file: paired with its TypeScript source, or why it could not be.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum CompiledFile {
    Mapped {
        compiled: Utf8PathBuf,
        source: Utf8PathBuf,
        calls: Vec<MappedCall>,
    },
    Unmapped {
        compiled: Utf8PathBuf,
        reason: String,
    },
}

/// A call on a compiled line, by the name it calls, and where the TypeScript wrote it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MappedCall {
    compiled_line: NonZeroU32,
    name: String,
    line: NonZeroU32,
    column: NonZeroU32,
}

/// Where each compiled line's calls were written, by compiled file.
pub(super) struct LineMap {
    files: BTreeMap<Utf8PathBuf, FileLines>,
}

enum FileLines {
    Mapped {
        source: Utf8PathBuf,
        /// Each compiled line's calls, in the order they appear on it.
        lines: BTreeMap<NonZeroU32, Vec<(String, SourcePoint)>>,
    },
    Unmapped {
        reason: String,
    },
}

#[derive(Clone, Copy)]
struct SourcePoint {
    line: NonZeroU32,
    column: NonZeroU32,
}

/// Where the report places a compiled line.
pub(super) enum LinePlace {
    /// The TypeScript line and column of the call.
    Source(SourcePosition),
    /// The compiled line, because the map cannot name its TypeScript.
    Compiled {
        position: SourcePosition,
        gap: LineMapGap,
    },
}

/// Why a compiled line has no TypeScript position.
pub(super) enum LineMapGap {
    /// `oja-gwt test` could not pair the file, for the reason it recorded.
    FileUnmapped { reason: String },
    /// The file is not in the map: the run named no line in it.
    FileAbsent,
    /// The file is paired, and no call on this line is the one asked for.
    NoCall { name: CallName },
}

/// The call a line is placed by: one function's name, or the line's first call.
#[derive(Clone)]
pub(super) enum CallName {
    Named(String),
    First,
}

impl LineMap {
    pub(super) fn new(file: LineMapFile) -> Self {
        let files = file
            .files
            .into_iter()
            .map(|file| match file {
                CompiledFile::Mapped {
                    compiled,
                    source,
                    calls,
                } => {
                    let mut lines: BTreeMap<_, Vec<_>> = BTreeMap::new();
                    for call in calls {
                        lines.entry(call.compiled_line).or_default().push((
                            call.name,
                            SourcePoint {
                                line: call.line,
                                column: call.column,
                            },
                        ));
                    }
                    (compiled, FileLines::Mapped { source, lines })
                }
                CompiledFile::Unmapped { compiled, reason } => {
                    (compiled, FileLines::Unmapped { reason })
                }
            })
            .collect();
        Self { files }
    }

    /// The TypeScript position of the call `name` on `line` of the compiled `file`, or that
    /// compiled line and why it has no TypeScript position.
    pub(super) fn place(&self, file: &Utf8Path, line: NonZeroU32, name: CallName) -> LinePlace {
        let compiled = |gap| LinePlace::Compiled {
            position: SourcePosition {
                file: file.to_owned(),
                line: line.get(),
                column: 1,
            },
            gap,
        };
        match self.files.get(file) {
            None => compiled(LineMapGap::FileAbsent),
            Some(FileLines::Unmapped { reason }) => compiled(LineMapGap::FileUnmapped {
                reason: reason.clone(),
            }),
            Some(FileLines::Mapped { source, lines }) => {
                let calls = lines.get(&line).map_or([].as_slice(), Vec::as_slice);
                let found = match &name {
                    CallName::Named(wanted) => calls
                        .iter()
                        .find(|(called, _)| called == wanted)
                        .map(|(_, point)| point),
                    CallName::First => calls.first().map(|(_, point)| point),
                };
                match found {
                    Some(point) => LinePlace::Source(SourcePosition {
                        file: source.clone(),
                        line: point.line.get(),
                        column: point.column.get(),
                    }),
                    None => compiled(LineMapGap::NoCall { name }),
                }
            }
        }
    }
}

impl LineMapGap {
    /// The sentence the case's output carries for a line placed in compiled Luau.
    pub(super) fn sentence(&self, file: &Utf8Path, line: NonZeroU32) -> String {
        match self {
            Self::FileUnmapped { reason } => {
                format!("{file}:{line} is not mapped to TypeScript: {reason}")
            }
            Self::FileAbsent => format!("{file}:{line} is not in line-map.json"),
            Self::NoCall {
                name: CallName::Named(name),
            } => format!("{file}:{line} has no call to {name} in line-map.json"),
            Self::NoCall {
                name: CallName::First,
            } => format!("{file}:{line} has no call in line-map.json"),
        }
    }
}
