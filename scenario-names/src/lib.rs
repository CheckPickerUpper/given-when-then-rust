//! The names a `scenarios!` declaration gives, parsed by one rule that both the macro and the
//! report reader use.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod steps;

/// Whether `name` is lower snake case: lowercase ASCII words of letters and digits, joined by
/// single underscores, starting with a letter.
#[must_use]
pub fn is_lower_snake_case(name: &str) -> bool {
    let Some(initial) = name.bytes().next() else {
        return false;
    };
    initial.is_ascii_lowercase()
        && name.split('_').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

/// Rust path keywords that cannot name a generated module or test function.
pub const RUST_PATH_KEYWORDS: [&str; 3] = ["self", "super", "crate"];

/// Whether `name` is a Rust path keyword (`self`, `super`, or `crate`).
#[must_use]
pub fn is_rust_path_keyword(name: &str) -> bool {
    RUST_PATH_KEYWORDS.contains(&name)
}

/// A dotted lower snake case behavior ID, such as `checkout.member_discount`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct BehaviorId(String);

impl BehaviorId {
    /// The dotted behavior ID text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a string could not be parsed as a behavior ID.
#[derive(Debug, Error)]
pub enum BehaviorIdRefusal {
    #[error("{value:?}. Use a dotted lower snake case ID such as checkout.member_discount")]
    NotDottedLowerSnakeCase { value: String },
    #[error(
        "{value:?} uses Rust path keyword {segment:?}; `self`, `super`, and `crate` cannot be behavior segments"
    )]
    PathKeywordSegment { value: String, segment: String },
}

impl TryFrom<String> for BehaviorId {
    type Error = BehaviorIdRefusal;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if !value.contains('.') || !value.split('.').all(is_lower_snake_case) {
            return Err(BehaviorIdRefusal::NotDottedLowerSnakeCase { value });
        }
        if let Some(segment) = value
            .split('.')
            .find(|segment| is_rust_path_keyword(segment))
        {
            return Err(BehaviorIdRefusal::PathKeywordSegment {
                segment: segment.to_owned(),
                value,
            });
        }
        Ok(Self(value))
    }
}

impl From<BehaviorId> for String {
    fn from(id: BehaviorId) -> Self {
        id.0
    }
}

/// A scenario's tag, such as `payments`: always lower snake case.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Tag(String);

impl Tag {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a text is not a tag.
#[derive(Debug, Error)]
pub enum TagRefusal {
    #[error("The tag {tag:?} is not lower snake case, such as gift_cards")]
    NotLowerSnakeCase { tag: String },
}

impl TryFrom<String> for Tag {
    type Error = TagRefusal;

    fn try_from(tag: String) -> Result<Self, Self::Error> {
        if is_lower_snake_case(&tag) {
            Ok(Self(tag))
        } else {
            Err(TagRefusal::NotLowerSnakeCase { tag })
        }
    }
}

impl From<Tag> for String {
    fn from(tag: Tag) -> Self {
        tag.0
    }
}
