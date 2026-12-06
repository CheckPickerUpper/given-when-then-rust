use std::fmt::Debug;

use serde::Serialize;
use serde_json::{Map, Value};
use thiserror::Error;

use crate::expectation::{AssertionMode, Expectation, ExpectationPolarity};

use super::{Builtin, BuiltinMatcher, Comparison, ComparisonEvidence, Matcher, MatcherDescription};

pub(super) const DEFINITION: BuiltinMatcher = BuiltinMatcher {
    description: MatcherDescription {
        id: "to_match_json_subset",
        name: "Match a JSON object subset",
        explanation: "Checks that the requested fields exist. Nested objects follow the same subset rule. Arrays and scalars must equal their expected values.",
        example: "expect(profile).to_match_json_subset(json!({\"active\": true}));",
    },
    arguments: "expected",
};

impl<Received: Debug + Serialize, Mode: AssertionMode, Polarity: ExpectationPolarity>
    Expectation<Received, Mode, Polarity>
{
    /// Asserts that the received value serializes to a JSON object containing
    /// all requested fields. Nested objects are subsets too. Arrays and scalars
    /// are compared as whole values. An expected value other than an object is
    /// refused. When serialization fails, the received value is shown with
    /// [`Debug`].
    ///
    /// ```text
    /// use given_when_then::expect;
    /// use serde_json::json;
    /// #[derive(Debug, serde::Serialize)]
    /// struct Profile { name: &'static str, active: bool }
    ///
    /// let profile = Profile { name: "Mara", active: true };
    /// expect(profile).to_match_json_subset(json!({"active": true}));
    /// ```
    ///
    /// # Panics
    /// Panics at the call site when the assertion fails or the comparison is refused.
    #[track_caller]
    pub fn to_match_json_subset(self, expected: Value) {
        self.assert_builtin(JsonSubset(expected));
    }
}

struct JsonSubset(Value);

impl Builtin for JsonSubset {
    const DEFINITION: BuiltinMatcher = DEFINITION;
}

#[derive(Debug, Error)]
enum JsonSubsetRefusal {
    #[error("The expected JSON subset must be an object.")]
    ExpectedObject,
    #[error("The received value could not be serialized to JSON: {source}")]
    SerializeReceived {
        #[source]
        source: serde_json::Error,
    },
}

struct JsonSubsetEvidence<Received> {
    expected: Value,
    received: JsonReceived<Received>,
}

enum JsonReceived<Received> {
    Serialized(Value),
    Original(Received),
}

impl<Received: Debug> ComparisonEvidence for JsonSubsetEvidence<Received> {
    fn expected(&self) -> String {
        format!("{:#}", self.expected)
    }

    fn received(&self) -> String {
        match &self.received {
            JsonReceived::Serialized(json) => format!("{json:#}"),
            JsonReceived::Original(value) => format!("{value:#?}"),
        }
    }
}

impl<Received: Debug + Serialize> Matcher<Received> for JsonSubset {
    type Evidence = JsonSubsetEvidence<Received>;
    type Refusal = JsonSubsetRefusal;

    fn compare(self, received: Received) -> Comparison<Self::Evidence, Self::Refusal> {
        let json = match serde_json::to_value(&received) {
            Ok(json) => json,
            Err(source) => {
                return Comparison::Refused {
                    evidence: JsonSubsetEvidence {
                        expected: self.0,
                        received: JsonReceived::Original(received),
                    },
                    reason: JsonSubsetRefusal::SerializeReceived { source },
                };
            }
        };
        let Value::Object(expected) = &self.0 else {
            return Comparison::Refused {
                evidence: JsonSubsetEvidence {
                    expected: self.0,
                    received: JsonReceived::Serialized(json),
                },
                reason: JsonSubsetRefusal::ExpectedObject,
            };
        };
        Comparison::from_match(
            contains_fields(&json, expected),
            JsonSubsetEvidence {
                expected: self.0,
                received: JsonReceived::Serialized(json),
            },
        )
    }
}

fn contains_fields(received: &Value, expected: &Map<String, Value>) -> bool {
    let Value::Object(fields) = received else {
        return false;
    };
    expected.iter().all(|(field, value)| {
        let Some(received) = fields.get(field) else {
            return false;
        };
        match value {
            Value::Object(expected) => contains_fields(received, expected),
            Value::Array(_)
            | Value::Bool(_)
            | Value::Number(_)
            | Value::Null
            | Value::String(_) => received == value,
        }
    })
}
