use std::time::Duration;

use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{
    AdditionalStep, AdditionalStepLabel, PhaseSteps, ScenarioSteps,
};
use given_when_then::scenario_run::{
    PhaseOccurrence, RecordedStep, RecordedStepPosition, ScenarioProgress, StepAddress, StepPhase,
    StepPosition,
};

use crate::run_input_wire::{
    WireAdditionalStep, WirePhaseSteps, WireScenarioProgress, WireScenarioSteps,
    WireSourcePosition, WireStepRef,
};

pub(crate) fn duration_milliseconds(duration: Duration) -> u64 {
    let Ok(millis) = u64::try_from(duration.as_millis()) else {
        return u64::MAX;
    };
    millis
}

pub(crate) fn u32_to_usize_saturating(value: u32) -> usize {
    let Ok(converted) = usize::try_from(value) else {
        return usize::MAX;
    };
    converted
}

pub(crate) fn wire_source_position(position: SourcePosition) -> WireSourcePosition {
    WireSourcePosition {
        file: position.file,
        line: u32_to_usize_saturating(position.line),
        column: Some(u32_to_usize_saturating(position.column)),
    }
}

pub(crate) fn convert_scenario_steps(steps: &ScenarioSteps) -> WireScenarioSteps {
    let mut then_additional = convert_additional_steps(&steps.then.additional);
    for later in &steps.later {
        then_additional.push(WireAdditionalStep {
            label: AdditionalStepLabel::And,
            sentence: later.when.primary.clone(),
        });
        then_additional.extend(convert_additional_steps(&later.when.additional));
        then_additional.push(WireAdditionalStep {
            label: AdditionalStepLabel::And,
            sentence: later.then.primary.clone(),
        });
        then_additional.extend(convert_additional_steps(&later.then.additional));
    }
    WireScenarioSteps {
        given: convert_phase_steps(&steps.given),
        when: convert_phase_steps(&steps.when),
        then: WirePhaseSteps {
            primary: steps.then.primary.clone(),
            additional: then_additional,
        },
    }
}

pub(crate) fn empty_wire_steps() -> WireScenarioSteps {
    WireScenarioSteps {
        given: WirePhaseSteps {
            primary: String::new(),
            additional: Vec::new(),
        },
        when: WirePhaseSteps {
            primary: String::new(),
            additional: Vec::new(),
        },
        then: WirePhaseSteps {
            primary: String::new(),
            additional: Vec::new(),
        },
    }
}

fn convert_phase_steps(steps: &PhaseSteps<String>) -> WirePhaseSteps {
    WirePhaseSteps {
        primary: steps.primary.clone(),
        additional: convert_additional_steps(&steps.additional),
    }
}

fn convert_additional_steps(steps: &[AdditionalStep<String>]) -> Vec<WireAdditionalStep> {
    steps
        .iter()
        .map(|step| WireAdditionalStep {
            label: step.label,
            sentence: step.content.clone(),
        })
        .collect()
}

pub(crate) fn convert_then_step_position(position: RecordedStepPosition) -> WireStepRef {
    match position {
        RecordedStepPosition::Primary => WireStepRef::Primary {
            phase: StepPhase::Then,
        },
        RecordedStepPosition::Additional { ordinal, label } => WireStepRef::Additional {
            phase: StepPhase::Then,
            ordinal: ordinal.get(),
            label,
        },
    }
}

pub(crate) fn convert_recorded_step(recorded: RecordedStep, steps: &ScenarioSteps) -> WireStepRef {
    if recorded.occurrence == PhaseOccurrence::FIRST {
        return match recorded.position {
            RecordedStepPosition::Primary => WireStepRef::Primary {
                phase: recorded.phase,
            },
            RecordedStepPosition::Additional { ordinal, label } => WireStepRef::Additional {
                phase: recorded.phase,
                ordinal: ordinal.get(),
                label,
            },
        };
    }
    let ordinal = later_step_ordinal(steps, recorded.address());
    let label = match recorded.position {
        RecordedStepPosition::Primary => AdditionalStepLabel::And,
        RecordedStepPosition::Additional { label, .. } => label,
    };
    WireStepRef::Additional {
        phase: StepPhase::Then,
        ordinal,
        label,
    }
}

pub(crate) fn convert_step_address(address: StepAddress, steps: &ScenarioSteps) -> WireStepRef {
    if let Ok(declared) = steps.resolve_step(address) {
        return convert_recorded_step(declared.recorded, steps);
    }
    if address.occurrence == PhaseOccurrence::FIRST {
        return match address.position {
            StepPosition::Primary => WireStepRef::Primary {
                phase: address.phase,
            },
            StepPosition::Additional { ordinal } => WireStepRef::Additional {
                phase: address.phase,
                ordinal: ordinal.get(),
                label: AdditionalStepLabel::And,
            },
        };
    }
    WireStepRef::Additional {
        phase: StepPhase::Then,
        ordinal: later_step_ordinal(steps, address),
        label: AdditionalStepLabel::And,
    }
}

fn later_step_ordinal(steps: &ScenarioSteps, address: StepAddress) -> usize {
    let mut offset = steps.then.additional.len();
    let target_later = address.occurrence.get().get().saturating_sub(2);
    for (index, later) in steps.later.iter().enumerate() {
        let when_count = 1 + later.when.additional.len();
        if index < target_later {
            offset += when_count + 1 + later.then.additional.len();
            continue;
        }
        match address.phase {
            StepPhase::Given | StepPhase::When => match address.position {
                StepPosition::Primary => return offset + 1,
                StepPosition::Additional { ordinal } => return offset + 1 + ordinal.get(),
            },
            StepPhase::Then => match address.position {
                StepPosition::Primary => return offset + when_count + 1,
                StepPosition::Additional { ordinal } => {
                    return offset + when_count + 1 + ordinal.get();
                }
            },
        }
    }
    offset + 1
}

pub(crate) fn convert_scenario_progress(
    progress: ScenarioProgress,
    steps: &ScenarioSteps,
) -> WireScenarioProgress {
    match progress {
        ScenarioProgress::BeforeStep { .. } => WireScenarioProgress::BeforeStep,
        ScenarioProgress::InStep { step } | ScenarioProgress::SkippedStep { step } => {
            WireScenarioProgress::InStep {
                step: convert_step_address(step, steps),
            }
        }
        ScenarioProgress::AllStepsPassed => WireScenarioProgress::AllStepsPassed,
    }
}
