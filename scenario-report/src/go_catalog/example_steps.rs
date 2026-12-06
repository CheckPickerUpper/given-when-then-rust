//! Match each filled example step to its declaration.

use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::ScenarioSteps;
use given_when_then::scenario_run::RecordedStep;
use thiserror::Error;

use crate::native_catalog::NativeStep;

#[derive(Debug, Error)]
pub enum GoExampleStepsRefusal {
    #[error(
        "This example omits filled steps. Example {filled_key:?} at {filled_position} records them"
    )]
    UnfilledRow {
        filled_key: String,
        filled_position: SourcePosition,
    },
    #[error("Missing the declared {step} at {position}")]
    Missing {
        step: RecordedStep,
        position: SourcePosition,
    },
    #[error("Unexpected {step} at {position}")]
    Unexpected {
        step: RecordedStep,
        position: SourcePosition,
    },
    #[error("Found {observed} at {actual_position}, expected {declared} at {declared_position}")]
    Mismatch {
        observed: RecordedStep,
        actual_position: SourcePosition,
        declared: RecordedStep,
        declared_position: SourcePosition,
    },
}

pub(super) fn check_example_steps(
    declared: &ScenarioSteps<NativeStep>,
    example: &ScenarioSteps<NativeStep>,
) -> Result<(), Box<GoExampleStepsRefusal>> {
    let mut declaration = declared.ordered();
    let mut filled = example.ordered();
    loop {
        let difference = match (declaration.next(), filled.next()) {
            (Some(expected), Some(observed))
                if observed.recorded == expected.recorded
                    && observed.content.position == expected.content.position =>
            {
                continue;
            }
            (Some(expected), Some(observed)) => GoExampleStepsRefusal::Mismatch {
                observed: observed.recorded,
                actual_position: observed.content.position.clone(),
                declared: expected.recorded,
                declared_position: expected.content.position.clone(),
            },
            (Some(expected), None) => GoExampleStepsRefusal::Missing {
                step: expected.recorded,
                position: expected.content.position.clone(),
            },
            (None, Some(observed)) => GoExampleStepsRefusal::Unexpected {
                step: observed.recorded,
                position: observed.content.position.clone(),
            },
            (None, None) => return Ok(()),
        };
        return Err(Box::new(difference));
    }
}
