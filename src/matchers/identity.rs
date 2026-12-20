use std::borrow::Cow;
use std::fmt::{self, Display};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::{BUILT_INS, BuiltinMatcher, equal};

const CUSTOM_PREFIX: &str = "custom:";

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MatcherId(MatcherKind);

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MatcherKind {
    BuiltIn(&'static str),
    Custom(CustomMatcherId),
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CustomMatcherId(Cow<'static, str>);

impl CustomMatcherId {
    pub(crate) fn new(id: impl Into<Cow<'static, str>>) -> Self {
        Self(id.into())
    }
}

impl MatcherId {
    pub(super) const fn builtin(matcher: &BuiltinMatcher) -> Self {
        Self(MatcherKind::BuiltIn(matcher.description.id))
    }

    #[must_use]
    pub fn custom(id: impl Into<Cow<'static, str>>) -> Self {
        Self::from(CustomMatcherId::new(id))
    }

    #[must_use]
    pub const fn kind(&self) -> &MatcherKind {
        &self.0
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            MatcherKind::BuiltIn(id) => id,
            MatcherKind::Custom(id) => &id.0,
        }
    }

    #[must_use]
    pub fn is_value_equality(&self) -> bool {
        match &self.0 {
            MatcherKind::BuiltIn(id) => *id == equal::DEFINITION.description.id,
            MatcherKind::Custom(_) => false,
        }
    }

    pub(super) fn builtin_arguments(&self) -> Option<&'static str> {
        match &self.0 {
            MatcherKind::BuiltIn(id) => BUILT_INS
                .iter()
                .find(|matcher| matcher.description.id == *id)
                .map(|matcher| matcher.arguments),
            MatcherKind::Custom(_) => None,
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
        BUILT_INS
            .iter()
            .find(|matcher| matcher.description.id == id)
            .map(Self::builtin)
            .ok_or_else(|| de::Error::custom(format_args!("Unknown built-in matcher ID {id:?}")))
    }
}
