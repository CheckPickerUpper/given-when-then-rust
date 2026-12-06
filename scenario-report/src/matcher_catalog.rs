//! Matcher descriptions recorded when the runner joins a run's catalogs.

use std::collections::{BTreeMap, btree_map::Entry};
use std::fmt;

use given_when_then::matchers::{MatcherDescription, MatcherId, builtin_matchers};
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::MatcherRegistration;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Whether the run saved the descriptions available to its assertions.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MatcherCatalog {
    Recorded { matchers: Vec<CatalogMatcher> },
    NotRecorded,
}

pub(super) struct MatcherLink<'report> {
    pub(super) number: usize,
    pub(super) name: &'report str,
}

impl MatcherCatalog {
    pub(super) fn matcher_link(&self, id: &MatcherId) -> Option<MatcherLink<'_>> {
        match self {
            Self::NotRecorded => None,
            Self::Recorded { matchers } => matchers
                .iter()
                .enumerate()
                .find(|(_, matcher)| &matcher.description.id == id)
                .map(|(index, matcher)| MatcherLink {
                    number: index + 1,
                    name: &matcher.description.name,
                }),
        }
    }
}

/// A matcher's description and the places that declared it.
#[derive(Debug, Deserialize, Serialize)]
pub struct CatalogMatcher {
    pub description: MatcherDescription<String, MatcherId>,
    pub sources: Vec<MatcherSource>,
}

/// The library or test code that supplied a description.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MatcherSource {
    BuiltIn,
    Scenario {
        binary: String,
        module: String,
        position: SourcePosition,
    },
    GoDeclaration {
        package: String,
        position: SourcePosition,
    },
    /// A `describeMatcher` call in a roblox-ts module.
    RobloxTsDeclaration {
        module: String,
        position: SourcePosition,
    },
}

impl MatcherSource {
    /// Whether the description came from the project's own declaration, which the matcher
    /// reference names, rather than from a library or a scenario's registration.
    pub(super) fn is_project_declaration(&self) -> bool {
        match self {
            Self::GoDeclaration { .. } | Self::RobloxTsDeclaration { .. } => true,
            Self::BuiltIn | Self::Scenario { .. } => false,
        }
    }
}

impl fmt::Display for MatcherSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn => formatter.write_str("the library's built-in matchers"),
            Self::Scenario {
                binary,
                module,
                position,
            } => {
                write!(formatter, "{binary} ({module}, {position})")
            }
            Self::GoDeclaration { package, position } => {
                write!(formatter, "{package} ({position})")
            }
            Self::RobloxTsDeclaration { module, position } => {
                write!(formatter, "{module} ({position})")
            }
        }
    }
}

pub(super) fn matcher_sources_text(sources: &[MatcherSource]) -> String {
    sources
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Two descriptions use the same matcher ID with different metadata.
#[derive(Debug, Error)]
#[error(
    "Matcher ID {id:?} has conflicting descriptions.\n{first_name:?} in {first_source}\n  {first_explanation}\n  {first_example}\n{second_name:?} in {second_source}\n  {second_explanation}\n  {second_example}",
    id = .first.description.id.as_str(),
    first_name = .first.description.name,
    first_source = matcher_sources_text(&.first.sources),
    first_explanation = .first.description.explanation,
    first_example = .first.description.example,
    second_name = .second.description.name,
    second_source = .second.source,
    second_explanation = .second.description.explanation,
    second_example = .second.description.example,
)]
pub struct MatcherConflict {
    pub first: CatalogMatcher,
    pub second: MatcherDeclaration,
}

/// One observed declaration, including the source that supplied its description.
#[derive(Debug)]
pub struct MatcherDeclaration {
    pub description: MatcherDescription<String, MatcherId>,
    pub source: MatcherSource,
}

pub(super) struct MatcherCatalogJoin {
    by_id: BTreeMap<MatcherId, CatalogMatcher>,
}

impl MatcherCatalogJoin {
    pub(super) fn with_builtins() -> Result<Self, Box<MatcherConflict>> {
        let mut catalog = Self {
            by_id: BTreeMap::new(),
        };
        for description in builtin_matchers() {
            catalog.add(MatcherDeclaration {
                description,
                source: MatcherSource::BuiltIn,
            })?;
        }
        Ok(catalog)
    }

    pub(super) fn add_registration(
        &mut self,
        binary: &str,
        module: &str,
        registration: MatcherRegistration,
    ) -> Result<(), Box<MatcherConflict>> {
        self.add(MatcherDeclaration {
            description: registration.description.into_catalog(),
            source: MatcherSource::Scenario {
                binary: binary.to_owned(),
                module: module.to_owned(),
                position: registration.position,
            },
        })
    }

    fn add(&mut self, declaration: MatcherDeclaration) -> Result<(), Box<MatcherConflict>> {
        let MatcherDeclaration {
            description,
            source,
        } = declaration;
        match self.by_id.entry(description.id.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(CatalogMatcher {
                    description,
                    sources: vec![source],
                });
            }
            Entry::Occupied(mut slot) if slot.get().description == description => {
                slot.get_mut().sources.push(source);
            }
            Entry::Occupied(slot) => {
                return Err(Box::new(MatcherConflict {
                    first: slot.remove(),
                    second: MatcherDeclaration {
                        description,
                        source,
                    },
                }));
            }
        }
        Ok(())
    }

    pub(super) fn finish(self) -> MatcherCatalog {
        MatcherCatalog::Recorded {
            matchers: self.by_id.into_values().collect(),
        }
    }
}
