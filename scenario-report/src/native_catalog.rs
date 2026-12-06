//! The scenario catalog fields shared by native runners.

use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{
    AdditionalStep, AdditionalStepLabel, LaterPhases, PhaseSteps, ScenarioSteps,
};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum NativeCases {
    Single(NativeSingle),
    Examples(Vec<NativeExample>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NativeSingle {
    pub(super) position: SourcePosition,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NativeSteps {
    given: NativePhase,
    when: NativePhase,
    then: NativePhase,
    /// The When and Then pairs a journey declares after its first Then; only roblox-ts runs write
    /// them.
    #[serde(default)]
    later: Vec<NativeLaterPhases>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeLaterPhases {
    when: NativePhase,
    then: NativePhase,
}

#[derive(Deserialize)]
struct NativePhase {
    #[serde(flatten)]
    primary: NativeStep,
    #[serde(default)]
    continuations: Vec<NativeContinuation>,
}

#[derive(Deserialize)]
struct NativeContinuation {
    label: AdditionalStepLabel,
    #[serde(flatten)]
    step: NativeStep,
}

#[derive(Deserialize)]
pub(super) struct NativeStep {
    sentence: String,
    pub(super) position: SourcePosition,
}

pub(super) fn read_native_steps<'input, Decoder>(
    decoder: Decoder,
) -> Result<ScenarioSteps<NativeStep>, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    NativeSteps::deserialize(decoder).map(Into::into)
}

impl From<NativeSteps> for ScenarioSteps<NativeStep> {
    fn from(steps: NativeSteps) -> Self {
        let NativeSteps {
            given,
            when,
            then,
            later,
        } = steps;
        Self {
            given: given.into(),
            when: when.into(),
            then: then.into(),
            later: later
                .into_iter()
                .map(|later| LaterPhases {
                    when: later.when.into(),
                    then: later.then.into(),
                })
                .collect(),
        }
    }
}

impl From<NativePhase> for PhaseSteps<NativeStep> {
    fn from(phase: NativePhase) -> Self {
        Self {
            primary: phase.primary,
            additional: phase
                .continuations
                .into_iter()
                .map(|continuation| AdditionalStep {
                    label: continuation.label,
                    content: continuation.step,
                })
                .collect(),
        }
    }
}

pub(super) fn step_sentences(steps: &ScenarioSteps<NativeStep>) -> ScenarioSteps {
    ScenarioSteps {
        given: phase_sentences(&steps.given),
        when: phase_sentences(&steps.when),
        then: phase_sentences(&steps.then),
        later: steps
            .later
            .iter()
            .map(|later| LaterPhases {
                when: phase_sentences(&later.when),
                then: phase_sentences(&later.then),
            })
            .collect(),
    }
}

fn phase_sentences(phase: &PhaseSteps<NativeStep>) -> PhaseSteps<String> {
    PhaseSteps {
        primary: phase.primary.sentence.clone(),
        additional: phase
            .additional
            .iter()
            .map(|step| AdditionalStep {
                label: step.label,
                content: step.content.sentence.clone(),
            })
            .collect(),
    }
}

#[derive(Deserialize)]
pub(super) struct NativeExample {
    pub(super) key: String,
    pub(super) input: Value,
    pub(super) position: SourcePosition,
    #[serde(default, deserialize_with = "read_example_steps")]
    pub(super) steps: Option<ScenarioSteps<NativeStep>>,
}

fn read_example_steps<'input, Decoder>(
    decoder: Decoder,
) -> Result<Option<ScenarioSteps<NativeStep>>, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    read_native_steps(decoder).map(Some)
}

impl NativeExample {
    pub(super) fn step_sentences(&self, declared: &ScenarioSteps) -> ScenarioSteps {
        self.steps
            .as_ref()
            .map_or_else(|| declared.clone(), step_sentences)
    }
}
