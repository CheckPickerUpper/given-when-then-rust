//! Decode the distinct Todo and written scenario shapes in a Go catalog.

use std::fmt;
use std::marker::PhantomData;

use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{ScenarioRun, Tag};
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use crate::native_catalog::{NativeCases, NativeExample, NativeSingle, NativeSteps};
use crate::run_facts::read_present;

use super::{GoScenario, GoScenarioBody, GoWrittenScenario};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GoScenarioWire {
    package: String,
    id: String,
    sentence: String,
    #[serde(default)]
    tags: Vec<Tag>,
    position: SourcePosition,
    #[serde(default, deserialize_with = "read_present_object")]
    todo: Option<GoTodoWire>,
    #[serde(default, deserialize_with = "read_present_object")]
    skip: Option<GoSkipWire>,
    #[serde(default, deserialize_with = "read_present")]
    test: Option<String>,
    #[serde(default, deserialize_with = "read_present")]
    steps: Option<NativeSteps>,
    #[serde(default, deserialize_with = "read_present")]
    single: Option<NativeSingle>,
    #[serde(default, deserialize_with = "read_present")]
    examples: Option<Vec<NativeExample>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoTodoWire {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoSkipWire {
    reason: String,
}

fn read_present_object<'input, Object, Decoder>(
    decoder: Decoder,
) -> Result<Option<Object>, Decoder::Error>
where
    Object: Deserialize<'input>,
    Decoder: Deserializer<'input>,
{
    struct ObjectVisitor<Object>(PhantomData<Object>);

    impl<'input, Object: Deserialize<'input>> Visitor<'input> for ObjectVisitor<Object> {
        type Value = Object;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an object")
        }

        fn visit_map<Map: MapAccess<'input>>(self, map: Map) -> Result<Self::Value, Map::Error> {
            Object::deserialize(MapAccessDeserializer::new(map))
        }
    }

    decoder
        .deserialize_map(ObjectVisitor(PhantomData))
        .map(Some)
}

#[derive(Debug, Error)]
pub(super) enum GoScenarioWireRefusal {
    #[error("Go Todo {behavior:?} at {position} also records written fields {fields:?}")]
    TodoWithWrittenFields {
        behavior: String,
        position: SourcePosition,
        fields: Vec<&'static str>,
    },
    #[error(
        "Written Go scenario {behavior:?} at {position} needs a test, steps, and either single or examples. It records {fields:?}"
    )]
    WrittenShape {
        behavior: String,
        position: SourcePosition,
        fields: Vec<&'static str>,
    },
    #[error("Go scenario {behavior:?} at {position} has a blank skip reason {reason:?}")]
    BlankSkipReason {
        behavior: String,
        position: SourcePosition,
        reason: String,
    },
}

impl TryFrom<GoScenarioWire> for GoScenario {
    type Error = GoScenarioWireRefusal;

    fn try_from(wire: GoScenarioWire) -> Result<Self, Self::Error> {
        let GoScenarioWire {
            package,
            id,
            sentence,
            tags,
            position,
            todo,
            skip,
            test,
            steps,
            single,
            examples,
        } = wire;
        let fields = [
            ("skip", skip.is_some()),
            ("test", test.is_some()),
            ("steps", steps.is_some()),
            ("single", single.is_some()),
            ("examples", examples.is_some()),
        ];
        let written_fields = || {
            fields
                .into_iter()
                .filter(|(_, present)| *present)
                .map(|(field, _)| field)
                .collect()
        };
        let invalid_written = || GoScenarioWireRefusal::WrittenShape {
            behavior: id.clone(),
            position: position.clone(),
            fields: written_fields(),
        };
        let body = match (todo, skip, test, steps, single, examples) {
            (Some(GoTodoWire {}), None, None, None, None, None) => GoScenarioBody::ToDo,
            (Some(GoTodoWire {}), ..) => {
                return Err(GoScenarioWireRefusal::TodoWithWrittenFields {
                    behavior: id,
                    position,
                    fields: written_fields(),
                });
            }
            (None, skip, Some(test), Some(steps), single, examples) => {
                let cases = match (single, examples) {
                    (Some(single), None) => NativeCases::Single(single),
                    (None, Some(examples)) => NativeCases::Examples(examples),
                    (None, None) | (Some(_), Some(_)) => return Err(invalid_written()),
                };
                let run = match skip {
                    None => ScenarioRun::Runs,
                    Some(GoSkipWire { reason }) if reason.trim().is_empty() => {
                        return Err(GoScenarioWireRefusal::BlankSkipReason {
                            behavior: id,
                            position,
                            reason,
                        });
                    }
                    Some(GoSkipWire { reason }) => ScenarioRun::Skipped { reason },
                };
                GoScenarioBody::Written(Box::new(GoWrittenScenario {
                    test,
                    steps: steps.into(),
                    run,
                    cases,
                }))
            }
            (None, _, None, _, _, _) | (None, _, Some(_), None, _, _) => {
                return Err(invalid_written());
            }
        };
        Ok(Self {
            package,
            id,
            sentence,
            tags,
            position,
            body,
        })
    }
}
