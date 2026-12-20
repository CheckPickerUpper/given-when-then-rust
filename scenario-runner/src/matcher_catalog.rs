use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

use given_when_then::matchers::{MatcherDescription, MatcherId, MatcherKind, builtin_matchers};
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::MatcherRegistration;
use thiserror::Error;

use crate::run_input_wire::{CatalogMatcher, WireMatcherSource};
use crate::step_conversion::wire_source_position;

pub(crate) struct RegisteredMatcher {
    pub(crate) description: MatcherDescription<String, MatcherId>,
    pub(crate) source: RegisteredMatcherSource,
}

#[derive(Clone, Debug)]
pub(crate) enum RegisteredMatcherSource {
    BuiltIn,
    Scenario {
        binary: String,
        module: String,
        position: SourcePosition,
    },
}

impl fmt::Display for RegisteredMatcherSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn => formatter.write_str("the library's built-in matchers"),
            Self::Scenario {
                binary,
                module,
                position,
            } => write!(formatter, "{binary} ({module}, {position})"),
        }
    }
}

#[derive(Debug)]
pub(crate) struct MatcherDeclaration {
    pub(crate) description: MatcherDescription<String, MatcherId>,
    pub(crate) source: RegisteredMatcherSource,
}

#[derive(Debug, Error)]
#[error(
    "Matcher ID {id:?} has conflicting descriptions.\n{first_name:?} in {first_source}\n  {first_explanation}\n  {first_example}\n{second_name:?} in {second_source}\n  {second_explanation}\n  {second_example}",
    id = .first.description.id.as_str(),
    first_name = .first.description.name,
    first_source = .first.source,
    first_explanation = .first.description.explanation,
    first_example = .first.description.example,
    second_name = .second.description.name,
    second_source = .second.source,
    second_explanation = .second.description.explanation,
    second_example = .second.description.example,
)]
pub(crate) struct MatcherConflict {
    pub(crate) first: MatcherDeclaration,
    pub(crate) second: MatcherDeclaration,
}

pub(crate) struct ScenarioMatcherRegistration<'run> {
    pub(crate) binary: &'run str,
    pub(crate) module: &'run str,
    pub(crate) registration: MatcherRegistration,
}

pub(crate) struct MatcherCatalogBuilder {
    by_id: BTreeMap<MatcherId, RegisteredMatcher>,
}

impl MatcherCatalogBuilder {
    pub(crate) fn with_builtins() -> Result<Self, Box<MatcherConflict>> {
        let mut catalog = Self {
            by_id: BTreeMap::new(),
        };
        for description in builtin_matchers() {
            catalog.add(MatcherDeclaration {
                description,
                source: RegisteredMatcherSource::BuiltIn,
            })?;
        }
        Ok(catalog)
    }

    pub(crate) fn add_registration(
        &mut self,
        entry: ScenarioMatcherRegistration<'_>,
    ) -> Result<(), Box<MatcherConflict>> {
        self.add(MatcherDeclaration {
            description: entry.registration.description.into_catalog(),
            source: RegisteredMatcherSource::Scenario {
                binary: entry.binary.to_owned(),
                module: entry.module.to_owned(),
                position: entry.registration.position,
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
                slot.insert(RegisteredMatcher {
                    description,
                    source,
                });
            }
            Entry::Occupied(slot) if slot.get().description == description => {}
            Entry::Occupied(slot) => {
                let first = slot.remove();
                return Err(Box::new(MatcherConflict {
                    first: MatcherDeclaration {
                        description: first.description,
                        source: first.source,
                    },
                    second: MatcherDeclaration {
                        description,
                        source,
                    },
                }));
            }
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Vec<CatalogMatcher> {
        self.by_id
            .into_values()
            .map(|registered| CatalogMatcher {
                id: wire_matcher_id(&registered.description.id),
                name: registered.description.name,
                explanation: registered.description.explanation,
                example: registered.description.example,
                source: match registered.source {
                    RegisteredMatcherSource::BuiltIn => WireMatcherSource::BuiltIn,
                    RegisteredMatcherSource::Scenario {
                        binary,
                        module,
                        position,
                    } => WireMatcherSource::Declared {
                        container: format!("{binary} ({module})"),
                        position: wire_source_position(position),
                    },
                },
            })
            .collect()
    }
}

pub(crate) fn wire_matcher_id(id: &MatcherId) -> String {
    match id.kind() {
        MatcherKind::BuiltIn(name) => (*name).to_owned(),
        MatcherKind::Custom(_) => format!("custom:{}", id.as_str()),
    }
}
