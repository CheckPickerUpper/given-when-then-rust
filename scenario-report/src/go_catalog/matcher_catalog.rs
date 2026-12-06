//! The matcher descriptions a version 3 Go catalog records.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use given_when_then::matchers::{MatcherDescription, MatcherId, MatcherKind};
use given_when_then::panic_location::SourcePosition;
use serde::Deserialize;
use thiserror::Error;

use super::super::matcher_catalog::{CatalogMatcher, MatcherSource, matcher_sources_text};
use super::{GoCatalogRefusal, check_position};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GoMatcherEntry {
    description: MatcherDescription<String, MatcherId>,
    sources: Vec<GoMatcherWireSource>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum GoMatcherWireSource {
    BuiltIn {},
    GoDeclaration {
        package: String,
        position: SourcePosition,
    },
}

impl From<GoMatcherWireSource> for MatcherSource {
    fn from(source: GoMatcherWireSource) -> Self {
        match source {
            GoMatcherWireSource::BuiltIn {} => Self::BuiltIn,
            GoMatcherWireSource::GoDeclaration { package, position } => {
                Self::GoDeclaration { package, position }
            }
        }
    }
}

fn report_sources(sources: &[GoMatcherWireSource]) -> Vec<MatcherSource> {
    sources.iter().cloned().map(Into::into).collect()
}

/// Why a matcher description in a Go catalog could not be recorded.
#[derive(Debug, Error)]
pub enum GoMatcherCatalogRefusal {
    #[error("{matcher} names a Luau matcher, which no Go catalog can declare", matcher = matcher_name(.id))]
    LuauMatcher { id: MatcherId },
    #[error("{matcher} has no recorded definition source", matcher = matcher_name(.id))]
    MissingSource { id: MatcherId },
    #[error("{matcher} has a blank ID in {sources}", matcher = matcher_name(.id), sources = matcher_sources_text(.sources))]
    BlankIdentity {
        id: MatcherId,
        sources: Vec<MatcherSource>,
    },
    #[error("{matcher} has a blank {field} in {sources}", matcher = matcher_name(.id), sources = matcher_sources_text(.sources))]
    BlankDescription {
        id: MatcherId,
        field: &'static str,
        sources: Vec<MatcherSource>,
    },
    #[error(
        "{matcher} is recorded twice. First sources: {first}. Repeated sources: {second}",
        matcher = matcher_name(.id),
        first = matcher_sources_text(.first),
        second = matcher_sources_text(.second)
    )]
    DuplicateIdentity {
        id: MatcherId,
        first: Vec<MatcherSource>,
        second: Vec<MatcherSource>,
    },
    #[error("{matcher} repeats its definition source {definition}", matcher = matcher_name(.id))]
    DuplicateSource {
        id: MatcherId,
        definition: Box<MatcherSource>,
    },
    #[error("{matcher} expects {expected} and records {actual}", matcher = matcher_name(.id))]
    SourceKind {
        id: MatcherId,
        expected: &'static str,
        actual: Box<MatcherSource>,
    },
    #[error("{matcher} records a blank package {package:?} at {position}", matcher = matcher_name(.id))]
    BlankPackage {
        id: MatcherId,
        package: String,
        position: SourcePosition,
    },
    #[error("{matcher} has an invalid definition source {definition}: {source}", matcher = matcher_name(.id))]
    InvalidPosition {
        id: MatcherId,
        definition: Box<MatcherSource>,
        #[source]
        source: Box<GoCatalogRefusal>,
    },
}

fn matcher_name(id: &MatcherId) -> String {
    let kind = match id.kind() {
        MatcherKind::BuiltIn(_) | MatcherKind::Go(_) => "Built-in",
        MatcherKind::Luau(_) => "Luau built-in",
        MatcherKind::Custom(_) => "Custom",
    };
    format!("{kind} Go matcher {:?}", id.as_str())
}

pub(super) fn read_matcher_entries(
    entries: Vec<GoMatcherEntry>,
) -> Result<Vec<CatalogMatcher>, GoMatcherCatalogRefusal> {
    let mut seen = BTreeMap::new();
    for entry in &entries {
        check_matcher_entry(entry)?;
        match seen.entry(&entry.description.id) {
            Entry::Vacant(slot) => {
                slot.insert(entry.sources.as_slice());
            }
            Entry::Occupied(slot) => {
                return Err(GoMatcherCatalogRefusal::DuplicateIdentity {
                    id: entry.description.id.clone(),
                    first: report_sources(slot.get()),
                    second: report_sources(&entry.sources),
                });
            }
        }
    }
    Ok(entries
        .into_iter()
        .map(|entry| CatalogMatcher {
            description: entry.description,
            sources: entry.sources.into_iter().map(Into::into).collect(),
        })
        .collect())
}

fn check_matcher_entry(entry: &GoMatcherEntry) -> Result<(), GoMatcherCatalogRefusal> {
    let MatcherDescription {
        id,
        name,
        explanation,
        example,
    } = &entry.description;
    if entry.sources.is_empty() {
        return Err(GoMatcherCatalogRefusal::MissingSource { id: id.clone() });
    }
    if id.as_str().trim().is_empty() {
        return Err(GoMatcherCatalogRefusal::BlankIdentity {
            id: id.clone(),
            sources: report_sources(&entry.sources),
        });
    }
    for (field, text) in [
        ("name", name),
        ("explanation", explanation),
        ("example", example),
    ] {
        if text.trim().is_empty() {
            return Err(GoMatcherCatalogRefusal::BlankDescription {
                id: id.clone(),
                field,
                sources: report_sources(&entry.sources),
            });
        }
    }
    match id.kind() {
        MatcherKind::BuiltIn(_) | MatcherKind::Go(_) => check_builtin_source(id, &entry.sources),
        MatcherKind::Luau(_) => Err(GoMatcherCatalogRefusal::LuauMatcher { id: id.clone() }),
        MatcherKind::Custom(_) => check_go_sources(id, &entry.sources),
    }
}

fn check_builtin_source(
    id: &MatcherId,
    sources: &[GoMatcherWireSource],
) -> Result<(), GoMatcherCatalogRefusal> {
    for source in sources {
        match source {
            GoMatcherWireSource::BuiltIn {} => {}
            GoMatcherWireSource::GoDeclaration { .. } => {
                return Err(GoMatcherCatalogRefusal::SourceKind {
                    id: id.clone(),
                    expected: "the Go library's built-in matcher source",
                    actual: Box::new(source.clone().into()),
                });
            }
        }
    }
    if sources.len() > 1 {
        return Err(GoMatcherCatalogRefusal::DuplicateSource {
            id: id.clone(),
            definition: Box::new(MatcherSource::BuiltIn),
        });
    }
    Ok(())
}

fn check_go_sources(
    id: &MatcherId,
    sources: &[GoMatcherWireSource],
) -> Result<(), GoMatcherCatalogRefusal> {
    let mut seen = BTreeSet::new();
    for source in sources {
        match source {
            GoMatcherWireSource::GoDeclaration { package, position } => {
                if package.trim().is_empty() {
                    return Err(GoMatcherCatalogRefusal::BlankPackage {
                        id: id.clone(),
                        package: package.clone(),
                        position: position.clone(),
                    });
                }
                check_position("Matcher definition", position).map_err(|cause| {
                    GoMatcherCatalogRefusal::InvalidPosition {
                        id: id.clone(),
                        definition: Box::new(source.clone().into()),
                        source: Box::new(cause),
                    }
                })?;
                if !seen.insert((package, &position.file, position.line, position.column)) {
                    return Err(GoMatcherCatalogRefusal::DuplicateSource {
                        id: id.clone(),
                        definition: Box::new(source.clone().into()),
                    });
                }
            }
            GoMatcherWireSource::BuiltIn {} => {
                return Err(GoMatcherCatalogRefusal::SourceKind {
                    id: id.clone(),
                    expected: "a Go matcher definition",
                    actual: Box::new(MatcherSource::BuiltIn),
                });
            }
        }
    }
    Ok(())
}
