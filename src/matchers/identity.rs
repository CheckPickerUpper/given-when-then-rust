//! Matcher identity in assertions, catalogs and saved reports.

use std::borrow::Cow;
use std::fmt::{self, Display};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::{BUILT_INS, BuiltinMatcher, equal};

const CUSTOM_PREFIX: &str = "custom:";
const GO_PREFIX: &str = "go:";
const LUAU_PREFIX: &str = "luau:";
/// The Luau library's matcher that compares two values with `==`.
const LUAU_SAME_VALUE: &str = "to_be";

/// A stable matcher identity. Built-in and custom matchers have separate IDs
/// even when their names use the same text.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MatcherId(MatcherKind);

/// A Rust built-in, a built-in specific to Go or Luau, or a matcher the project declared.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MatcherKind {
    BuiltIn(&'static str),
    Go(GoMatcherId),
    Luau(LuauMatcherId),
    Custom(CustomMatcherId),
}

/// A custom matcher's ID within its declaration.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CustomMatcherId(Cow<'static, str>);

impl CustomMatcherId {
    pub(crate) fn new(id: impl Into<Cow<'static, str>>) -> Self {
        Self(id.into())
    }
}

/// The ID of a Go-only built-in, such as `to_wrap_error`. The Go catalog describes it.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct GoMatcherId(String);

impl GoMatcherId {
    fn from_suffix<Error: de::Error>(suffix: &str) -> Result<Self, Error> {
        if suffix.trim().is_empty() {
            return Err(Error::custom(format_args!(
                "A Go built-in matcher ID needs a name after {GO_PREFIX:?}, got {suffix:?}"
            )));
        }
        Ok(Self(suffix.to_owned()))
    }
}

/// The ID of a matcher the Luau scenario library builds in and this library does not, such as
/// `to_be`. The run's catalog describes it.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LuauMatcherId(String);

impl MatcherId {
    pub(super) const fn builtin(matcher: &BuiltinMatcher) -> Self {
        Self(MatcherKind::BuiltIn(matcher.description.id))
    }

    /// Creates the ID of a custom matcher from the name in its declaration.
    #[must_use]
    pub fn custom(id: impl Into<Cow<'static, str>>) -> Self {
        Self::from(CustomMatcherId::new(id))
    }

    /// The ID a Luau scenario library records for one of its built-in matchers: this library's
    /// built-in of that ID when it has one, such as `to_equal`, and otherwise the Luau library's
    /// own, such as `to_be`.
    #[must_use]
    pub fn luau_builtin(id: String) -> Self {
        match BUILT_INS
            .iter()
            .find(|matcher| matcher.description.id == id)
        {
            Some(matcher) => Self::builtin(matcher),
            None => Self(MatcherKind::Luau(LuauMatcherId(id))),
        }
    }

    /// The namespace and ID of the matcher as recorded by the assertion.
    #[must_use]
    pub const fn kind(&self) -> &MatcherKind {
        &self.0
    }

    /// The name from the matcher's description. Compare matcher IDs directly
    /// when looking up a catalog entry.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            MatcherKind::BuiltIn(id) => id,
            MatcherKind::Go(id) => &id.0,
            MatcherKind::Luau(id) => &id.0,
            MatcherKind::Custom(id) => &id.0,
        }
    }

    /// Whether the built-in comparison checks equality of two whole values. The Luau library's
    /// `to_be` does: its `==` holds for the same text or number, and its records name both values.
    #[must_use]
    pub fn is_value_equality(&self) -> bool {
        match &self.0 {
            MatcherKind::BuiltIn(id) => *id == equal::DEFINITION.description.id,
            MatcherKind::Luau(id) => id.0 == LUAU_SAME_VALUE,
            MatcherKind::Custom(_) | MatcherKind::Go(_) => false,
        }
    }

    pub(super) fn builtin_arguments(&self) -> Option<&'static str> {
        match &self.0 {
            MatcherKind::BuiltIn(id) => BUILT_INS
                .iter()
                .find(|matcher| matcher.description.id == *id)
                .map(|matcher| matcher.arguments),
            MatcherKind::Go(_) | MatcherKind::Luau(_) | MatcherKind::Custom(_) => None,
        }
    }
}

impl From<CustomMatcherId> for MatcherId {
    fn from(id: CustomMatcherId) -> Self {
        Self(MatcherKind::Custom(id))
    }
}

impl Display for MatcherId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for MatcherId {
    fn serialize<Encoder: Serializer>(
        &self,
        encoder: Encoder,
    ) -> Result<Encoder::Ok, Encoder::Error> {
        match &self.0 {
            MatcherKind::BuiltIn(id) => encoder.serialize_str(id),
            MatcherKind::Go(id) => encoder.collect_str(&format_args!("{GO_PREFIX}{}", id.0)),
            MatcherKind::Luau(id) => encoder.collect_str(&format_args!("{LUAU_PREFIX}{}", id.0)),
            MatcherKind::Custom(id) => {
                encoder.collect_str(&format_args!("{CUSTOM_PREFIX}{}", id.0))
            }
        }
    }
}

impl<'input> Deserialize<'input> for MatcherId {
    fn deserialize<Decoder: Deserializer<'input>>(
        decoder: Decoder,
    ) -> Result<Self, Decoder::Error> {
        let id = String::deserialize(decoder)?;
        if let Some(custom) = id.strip_prefix(CUSTOM_PREFIX) {
            return Ok(Self::custom(custom.to_owned()));
        }
        if let Some(go) = id.strip_prefix(GO_PREFIX) {
            return GoMatcherId::from_suffix(go).map(|id| Self(MatcherKind::Go(id)));
        }
        if let Some(luau) = id.strip_prefix(LUAU_PREFIX) {
            return Ok(Self(MatcherKind::Luau(LuauMatcherId(luau.to_owned()))));
        }
        BUILT_INS
            .iter()
            .find(|matcher| matcher.description.id == id)
            .map(Self::builtin)
            .ok_or_else(|| de::Error::custom(format_args!("Unknown built-in matcher ID {id:?}")))
    }
}
