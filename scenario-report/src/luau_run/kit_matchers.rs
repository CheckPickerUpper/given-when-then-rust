//! The matchers the Luau runner describes in its catalog, and the IDs its failed checks name.

use given_when_then::matchers::{MatcherDescription, MatcherId};
use given_when_then::panic_location::SourcePosition;
use serde::{Deserialize, Deserializer};

use crate::matcher_catalog::{CatalogMatcher, MatcherCatalog, MatcherSource};

/// The prefix the kit gives a matcher a project declared, as Rust and Go do.
const CUSTOM_PREFIX: &str = "custom:";

/// A matcher ID as the kit records it. A project's matcher keeps its `custom:` prefix; a kit
/// matcher that shares its ID with one of this library's built-ins, such as `to_equal`, is that
/// built-in; every other kit matcher, such as `to_be`, is a Luau built-in that the kit's catalog
/// describes.
#[derive(Clone)]
pub(super) struct KitMatcherId {
    pub(super) id: MatcherId,
    /// The method a check calls this matcher with: `toBe` for `to_be`, and `to` for a project's
    /// matcher, which a check passes to `expect(value).to(...)`.
    pub(super) method: String,
}

/// The method that calls a project's matcher.
const CUSTOM_METHOD: &str = "to";

impl<'input> Deserialize<'input> for KitMatcherId {
    fn deserialize<Decoder: Deserializer<'input>>(
        decoder: Decoder,
    ) -> Result<Self, Decoder::Error> {
        let id = String::deserialize(decoder)?;
        if let Some(custom) = id.strip_prefix(CUSTOM_PREFIX) {
            return Ok(Self {
                id: MatcherId::custom(custom.to_owned()),
                method: CUSTOM_METHOD.to_owned(),
            });
        }
        Ok(Self {
            method: kit_method_name(&id),
            id: MatcherId::luau_builtin(id),
        })
    }
}

/// `to_be_less_than` as the kit's method name `toBeLessThan`; the kit derives each ID the other
/// way, by putting an underscore before each capital.
pub(crate) fn kit_method_name(snake: &str) -> String {
    let mut words = snake.split('_');
    let mut method = words.next().unwrap_or_default().to_owned();
    for word in words {
        let mut letters = word.chars();
        if let Some(first) = letters.next() {
            method.extend(first.to_uppercase());
            method.push_str(letters.as_str());
        }
    }
    method
}

/// One matcher the kit's catalog describes, with where it came from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauMatcher {
    description: MatcherDescription<String, KitMatcherId>,
    sources: Vec<LuauMatcherSource>,
}

/// The kit itself, or the TypeScript module whose `describeMatcher` call declared the matcher.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum LuauMatcherSource {
    BuiltIn {},
    RobloxTsDeclaration {
        module: String,
        position: SourcePosition,
    },
}

/// The report's matcher reference for the kit's matchers, in the order the catalog lists them.
pub(super) fn kit_matcher_catalog(matchers: Vec<LuauMatcher>) -> MatcherCatalog {
    MatcherCatalog::Recorded {
        matchers: matchers
            .into_iter()
            .map(|matcher| CatalogMatcher {
                description: MatcherDescription {
                    id: matcher.description.id.id,
                    name: matcher.description.name,
                    explanation: matcher.description.explanation,
                    example: matcher.description.example,
                },
                sources: matcher
                    .sources
                    .into_iter()
                    .map(|source| match source {
                        LuauMatcherSource::BuiltIn {} => MatcherSource::BuiltIn,
                        LuauMatcherSource::RobloxTsDeclaration { module, position } => {
                            MatcherSource::RobloxTsDeclaration { module, position }
                        }
                    })
                    .collect(),
            })
            .collect(),
    }
}
