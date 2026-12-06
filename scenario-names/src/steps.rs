//! The ordered phases and steps declared by a scenario.

use std::fmt;
use std::num::{NonZeroUsize, ParseIntError};
use std::str::FromStr;

use serde::de::value::{Error as WordRefusal, StrDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

/// The three phases in run order.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepPhase {
    Given,
    When,
    Then,
}

impl fmt::Display for StepPhase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Given => "Given",
            Self::When => "When",
            Self::Then => "Then",
        })
    }
}

/// Which declaration of a phase a step belongs to, counted from one. A scenario declares Given
/// once; after its first Then it may declare When and Then again, so a journey's second When is
/// When occurrence 2.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct PhaseOccurrence(NonZeroUsize);

impl PhaseOccurrence {
    /// The phase's first declaration, the only one Given has.
    pub const FIRST: Self = Self(NonZeroUsize::MIN);

    /// The occurrence counted from one.
    #[must_use]
    pub const fn new(occurrence: NonZeroUsize) -> Self {
        Self(occurrence)
    }

    #[must_use]
    pub const fn get(self) -> NonZeroUsize {
        self.0
    }

    const fn is_first(self) -> bool {
        self.0.get() == 1
    }

    /// The occurrence a saved address writes: none for the first, which it leaves out.
    const fn saved(self) -> Option<Self> {
        if self.is_first() { None } else { Some(self) }
    }
}

/// A phase and which declaration of it, written `When` for the first and `When 2` after.
struct PhaseAt {
    phase: StepPhase,
    occurrence: PhaseOccurrence,
}

impl fmt::Display for PhaseAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.occurrence.is_first() {
            self.phase.fmt(formatter)
        } else {
            write!(formatter, "{} {}", self.phase, self.occurrence.0)
        }
    }
}

/// The label the author gives an additional step.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdditionalStepLabel {
    And,
    But,
}

/// The heading a step carries in its declaration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepLabel {
    Primary(StepPhase),
    Additional(AdditionalStepLabel),
}

impl fmt::Display for StepLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Primary(phase) => phase.fmt(formatter),
            Self::Additional(AdditionalStepLabel::And) => formatter.write_str("And"),
            Self::Additional(AdditionalStepLabel::But) => formatter.write_str("But"),
        }
    }
}

/// The primary step or one of the following steps, numbered from one within its phase.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StepPosition {
    #[default]
    Primary,
    Additional {
        ordinal: NonZeroUsize,
    },
}

/// A step's location in its scenario, ordered as the steps run.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "SavedStepAddress", into = "SavedStepAddress")]
pub struct StepAddress {
    pub phase: StepPhase,
    pub occurrence: PhaseOccurrence,
    pub position: StepPosition,
}

impl StepAddress {
    #[must_use]
    pub const fn primary(phase: StepPhase) -> Self {
        Self {
            phase,
            occurrence: PhaseOccurrence::FIRST,
            position: StepPosition::Primary,
        }
    }

    /// The key steps run in: occurrence first, then Given, When and Then, then position.
    fn run_order(&self) -> (PhaseOccurrence, StepPhase, StepPosition) {
        (self.occurrence, self.phase, self.position)
    }

    fn phase_at(&self) -> PhaseAt {
        PhaseAt {
            phase: self.phase,
            occurrence: self.occurrence,
        }
    }
}

impl Ord for StepAddress {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.run_order().cmp(&other.run_order())
    }
}

impl PartialOrd for StepAddress {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for StepAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.position {
            StepPosition::Primary => self.phase_at().fmt(formatter),
            StepPosition::Additional { ordinal } => {
                write!(formatter, "{} additional step {ordinal}", self.phase_at())
            }
        }
    }
}

/// A saved address: a bare phase for the first declaration's primary step, otherwise an object
/// whose `occurrence` is left out for the first declaration.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum SavedStepAddress {
    Primary(StepPhase),
    Additional {
        phase: StepPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence: Option<PhaseOccurrence>,
        ordinal: NonZeroUsize,
    },
    LaterPrimary {
        phase: StepPhase,
        occurrence: PhaseOccurrence,
    },
}

impl From<SavedStepAddress> for StepAddress {
    fn from(saved: SavedStepAddress) -> Self {
        match saved {
            SavedStepAddress::Primary(phase) => Self::primary(phase),
            SavedStepAddress::Additional {
                phase,
                occurrence,
                ordinal,
            } => Self {
                phase,
                occurrence: occurrence.unwrap_or(PhaseOccurrence::FIRST),
                position: StepPosition::Additional { ordinal },
            },
            SavedStepAddress::LaterPrimary { phase, occurrence } => Self {
                phase,
                occurrence,
                position: StepPosition::Primary,
            },
        }
    }
}

impl From<StepAddress> for SavedStepAddress {
    fn from(step: StepAddress) -> Self {
        match (step.position, step.occurrence.is_first()) {
            (StepPosition::Primary, true) => Self::Primary(step.phase),
            (StepPosition::Primary, false) => Self::LaterPrimary {
                phase: step.phase,
                occurrence: step.occurrence,
            },
            (StepPosition::Additional { ordinal }, _) => Self::Additional {
                phase: step.phase,
                occurrence: step.occurrence.saved(),
                ordinal,
            },
        }
    }
}

/// The position and authored label of a recorded step within a phase.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordedStepPosition {
    #[default]
    Primary,
    Additional {
        ordinal: NonZeroUsize,
        label: AdditionalStepLabel,
    },
}

/// The step as it was declared when the test binary was compiled.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "SavedRecordedStep", into = "SavedRecordedStep")]
pub struct RecordedStep {
    pub phase: StepPhase,
    pub occurrence: PhaseOccurrence,
    pub position: RecordedStepPosition,
}

impl RecordedStep {
    #[must_use]
    pub const fn primary(phase: StepPhase) -> Self {
        Self {
            phase,
            occurrence: PhaseOccurrence::FIRST,
            position: RecordedStepPosition::Primary,
        }
    }

    /// A step of the first Then.
    #[must_use]
    pub const fn then(position: RecordedStepPosition) -> Self {
        Self {
            phase: StepPhase::Then,
            occurrence: PhaseOccurrence::FIRST,
            position,
        }
    }

    #[must_use]
    pub const fn address(self) -> StepAddress {
        let position = match self.position {
            RecordedStepPosition::Primary => StepPosition::Primary,
            RecordedStepPosition::Additional { ordinal, .. } => {
                StepPosition::Additional { ordinal }
            }
        };
        StepAddress {
            phase: self.phase,
            occurrence: self.occurrence,
            position,
        }
    }

    #[must_use]
    pub const fn label(self) -> StepLabel {
        match self.position {
            RecordedStepPosition::Primary => StepLabel::Primary(self.phase),
            RecordedStepPosition::Additional { label, .. } => StepLabel::Additional(label),
        }
    }
}

impl fmt::Display for RecordedStep {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.position {
            RecordedStepPosition::Primary => self.address().fmt(formatter),
            RecordedStepPosition::Additional { .. } => {
                write!(formatter, "{} ({})", self.label(), self.address())
            }
        }
    }
}

/// Why a runner's textual step address could not be read.
#[derive(Debug, Error)]
pub enum RecordedStepRefusal {
    #[error("Step address {address:?} needs a continuation ordinal")]
    MissingOrdinal { address: String },
    #[error("Invalid word in step address {address:?}: {source}")]
    Word {
        address: String,
        #[source]
        source: WordRefusal,
    },
    #[error(
        "Invalid number in step address {address:?}. Use a positive decimal without leading zeros, and leave out `#1`"
    )]
    NumberSpelling { address: String },
    #[error("Invalid number in step address {address:?}: {source}")]
    Number {
        address: String,
        #[source]
        source: ParseIntError,
    },
    #[error("Step address {address:?} repeats Given, which a scenario declares once")]
    RepeatedGiven { address: String },
}

impl FromStr for RecordedStep {
    type Err = RecordedStepRefusal;

    /// Reads a runner's address as `phase` or `phase:label:ordinal`, where a later declaration of
    /// When or Then writes its phase as `when#2`.
    fn from_str(address: &str) -> Result<Self, Self::Err> {
        let invalid_word = |source| RecordedStepRefusal::Word {
            address: address.to_owned(),
            source,
        };
        let (phase, additional) = match address.split_once(':') {
            Some((phase, additional)) => (phase, Some(additional)),
            None => (address, None),
        };
        let (phase, occurrence) = match phase.split_once('#') {
            Some((phase, occurrence)) => (phase, read_number(address, occurrence, 2)?),
            None => (phase, NonZeroUsize::MIN),
        };
        let phase = StepPhase::deserialize(StrDeserializer::new(phase)).map_err(invalid_word)?;
        let occurrence = PhaseOccurrence(occurrence);
        if phase == StepPhase::Given && !occurrence.is_first() {
            return Err(RecordedStepRefusal::RepeatedGiven {
                address: address.to_owned(),
            });
        }
        let Some(additional) = additional else {
            return Ok(Self {
                phase,
                occurrence,
                position: RecordedStepPosition::Primary,
            });
        };
        let (label, ordinal) =
            additional
                .split_once(':')
                .ok_or_else(|| RecordedStepRefusal::MissingOrdinal {
                    address: address.to_owned(),
                })?;
        let label =
            AdditionalStepLabel::deserialize(StrDeserializer::new(label)).map_err(invalid_word)?;
        let ordinal = read_number(address, ordinal, 1)?;
        Ok(Self {
            phase,
            occurrence,
            position: RecordedStepPosition::Additional { label, ordinal },
        })
    }
}

/// Reads a decimal of at least `least` with no leading zero.
fn read_number(
    address: &str,
    digits: &str,
    least: usize,
) -> Result<NonZeroUsize, RecordedStepRefusal> {
    let spelling = || RecordedStepRefusal::NumberSpelling {
        address: address.to_owned(),
    };
    if !matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
        return Err(spelling());
    }
    let number: NonZeroUsize = digits
        .parse()
        .map_err(|source| RecordedStepRefusal::Number {
            address: address.to_owned(),
            source,
        })?;
    if number.get() < least {
        return Err(spelling());
    }
    Ok(number)
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum SavedRecordedStep {
    Primary(StepPhase),
    Additional {
        phase: StepPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence: Option<PhaseOccurrence>,
        ordinal: NonZeroUsize,
        label: AdditionalStepLabel,
    },
    LaterPrimary {
        phase: StepPhase,
        occurrence: PhaseOccurrence,
    },
}

impl From<SavedRecordedStep> for RecordedStep {
    fn from(saved: SavedRecordedStep) -> Self {
        match saved {
            SavedRecordedStep::Primary(phase) => Self::primary(phase),
            SavedRecordedStep::Additional {
                phase,
                occurrence,
                ordinal,
                label,
            } => Self {
                phase,
                occurrence: occurrence.unwrap_or(PhaseOccurrence::FIRST),
                position: RecordedStepPosition::Additional { ordinal, label },
            },
            SavedRecordedStep::LaterPrimary { phase, occurrence } => Self {
                phase,
                occurrence,
                position: RecordedStepPosition::Primary,
            },
        }
    }
}

impl From<RecordedStep> for SavedRecordedStep {
    fn from(step: RecordedStep) -> Self {
        match (step.position, step.occurrence.is_first()) {
            (RecordedStepPosition::Primary, true) => Self::Primary(step.phase),
            (RecordedStepPosition::Primary, false) => Self::LaterPrimary {
                phase: step.phase,
                occurrence: step.occurrence,
            },
            (RecordedStepPosition::Additional { ordinal, label }, _) => Self::Additional {
                phase: step.phase,
                occurrence: step.occurrence.saved(),
                ordinal,
                label,
            },
        }
    }
}

/// The steps declared by a complete scenario, by phase: Given, When and Then, then any further
/// When and Then pairs in the order the scenario declares them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(bound(deserialize = "PhaseSteps<Step>: Deserialize<'de>"))]
pub struct ScenarioSteps<Step = String> {
    pub given: PhaseSteps<Step>,
    pub when: PhaseSteps<Step>,
    pub then: PhaseSteps<Step>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub later: Vec<LaterPhases<Step>>,
}

/// A When and Then declared after an earlier Then, such as a journey's next action and its checks.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(bound(deserialize = "PhaseSteps<Step>: Deserialize<'de>"))]
pub struct LaterPhases<Step> {
    pub when: PhaseSteps<Step>,
    pub then: PhaseSteps<Step>,
}

/// One phase's primary step and its additional steps in declaration order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PhaseSteps<Step> {
    pub primary: Step,
    pub additional: Vec<AdditionalStep<Step>>,
}

/// One And or But in the declaration.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AdditionalStep<Step> {
    pub label: AdditionalStepLabel,
    #[serde(rename = "sentence")]
    pub content: Step,
}

/// A declared step with the address determined by its place in the scenario.
pub struct AddressedStep<'scenario, Step> {
    pub recorded: RecordedStep,
    pub content: &'scenario Step,
}

/// A recorded step address the saved declaration does not have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UndeclaredStep {
    /// The declaration has fewer declarations of the phase than the address counts.
    Phase {
        phase: StepPhase,
        occurrence: PhaseOccurrence,
        declared: usize,
    },
    /// The phase has fewer additional steps than the address counts.
    Additional {
        phase: StepPhase,
        occurrence: PhaseOccurrence,
        ordinal: NonZeroUsize,
        declared_additional: usize,
    },
}

impl fmt::Display for UndeclaredStep {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Phase {
                phase,
                occurrence,
                declared,
            } => write!(
                formatter,
                "The run recorded {}. The saved declaration declares {phase} {declared} times.",
                PhaseAt { phase, occurrence }
            ),
            Self::Additional {
                phase,
                occurrence,
                ordinal,
                declared_additional,
            } => {
                let at = PhaseAt { phase, occurrence };
                write!(
                    formatter,
                    "The run recorded {at} additional step {ordinal}. The saved declaration lists {declared_additional} additional steps in {at}."
                )
            }
        }
    }
}

/// Why the recorded step cannot be placed in the saved declaration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UnresolvedStep {
    #[error("{step}")]
    Undeclared { step: UndeclaredStep },
    #[error("The run recorded {recorded}. The saved declaration labels that step {declared}.")]
    DifferentLabel {
        recorded: RecordedStep,
        declared: StepLabel,
    },
}

impl From<UndeclaredStep> for UnresolvedStep {
    fn from(step: UndeclaredStep) -> Self {
        Self::Undeclared { step }
    }
}

impl<Step> ScenarioSteps<Step> {
    /// Makes a scenario with one step per phase.
    #[must_use]
    pub fn primary(given: Step, when: Step, then: Step) -> Self {
        Self {
            given: PhaseSteps::primary(given),
            when: PhaseSteps::primary(when),
            then: PhaseSteps::primary(then),
            later: Vec::new(),
        }
    }

    /// Each declared phase with its occurrence, in the order the steps run.
    fn phases(&self) -> impl Iterator<Item = (StepPhase, PhaseOccurrence, &PhaseSteps<Step>)> {
        let occurrences = std::iter::successors(Some(NonZeroUsize::MIN), |occurrence| {
            occurrence.checked_add(1)
        })
        .skip(1)
        .map(PhaseOccurrence);
        [
            (StepPhase::Given, PhaseOccurrence::FIRST, &self.given),
            (StepPhase::When, PhaseOccurrence::FIRST, &self.when),
            (StepPhase::Then, PhaseOccurrence::FIRST, &self.then),
        ]
        .into_iter()
        .chain(
            occurrences
                .zip(&self.later)
                .flat_map(|(occurrence, later)| {
                    [
                        (StepPhase::When, occurrence, &later.when),
                        (StepPhase::Then, occurrence, &later.then),
                    ]
                }),
        )
    }

    /// Every declared step in native execution order.
    pub fn ordered(&self) -> impl Iterator<Item = AddressedStep<'_, Step>> {
        self.phases()
            .flat_map(|(phase, occurrence, steps)| steps.ordered(phase, occurrence))
    }

    /// The declared phase an address names.
    fn phase(
        &self,
        phase: StepPhase,
        occurrence: PhaseOccurrence,
    ) -> Result<&PhaseSteps<Step>, UndeclaredStep> {
        let later = occurrence
            .0
            .get()
            .checked_sub(2)
            .map(|index| self.later.get(index));
        let declared = match (phase, later) {
            (StepPhase::Given, None) => Some(&self.given),
            (StepPhase::When, None) => Some(&self.when),
            (StepPhase::Then, None) => Some(&self.then),
            (StepPhase::Given, Some(_)) => None,
            (StepPhase::When, Some(later)) => later.map(|later| &later.when),
            (StepPhase::Then, Some(later)) => later.map(|later| &later.then),
        };
        declared.ok_or(UndeclaredStep::Phase {
            phase,
            occurrence,
            declared: match phase {
                StepPhase::Given => 1,
                StepPhase::When | StepPhase::Then => self.later.len() + 1,
            },
        })
    }

    /// Looks up a recorded address in this declaration.
    ///
    /// # Errors
    /// Returns the requested address and the declaration's size when it has no such step.
    pub fn resolve_step(
        &self,
        address: StepAddress,
    ) -> Result<AddressedStep<'_, Step>, UndeclaredStep> {
        let phase = self.phase(address.phase, address.occurrence)?;
        match address.position {
            StepPosition::Primary => Ok(phase.address_primary(address.phase, address.occurrence)),
            StepPosition::Additional { ordinal } => phase
                .additional
                .get(ordinal.get() - 1)
                .map(|step| step.at(address.phase, address.occurrence, ordinal))
                .ok_or(UndeclaredStep::Additional {
                    phase: address.phase,
                    occurrence: address.occurrence,
                    ordinal,
                    declared_additional: phase.additional.len(),
                }),
        }
    }

    /// Looks up the observed step and checks its label against the saved declaration.
    ///
    /// # Errors
    /// Returns the recorded and declared facts when the address or label disagrees.
    pub fn resolve_recorded_step(
        &self,
        recorded: RecordedStep,
    ) -> Result<AddressedStep<'_, Step>, UnresolvedStep> {
        let declared = self.resolve_step(recorded.address())?;
        if declared.recorded.label() != recorded.label() {
            return Err(UnresolvedStep::DifferentLabel {
                recorded,
                declared: declared.recorded.label(),
            });
        }
        Ok(declared)
    }
}

impl<Step> PhaseSteps<Step> {
    fn primary(primary: Step) -> Self {
        Self {
            primary,
            additional: Vec::new(),
        }
    }

    fn address_primary(
        &self,
        phase: StepPhase,
        occurrence: PhaseOccurrence,
    ) -> AddressedStep<'_, Step> {
        AddressedStep {
            recorded: RecordedStep {
                phase,
                occurrence,
                position: RecordedStepPosition::Primary,
            },
            content: &self.primary,
        }
    }

    fn ordered(
        &self,
        phase: StepPhase,
        occurrence: PhaseOccurrence,
    ) -> impl Iterator<Item = AddressedStep<'_, Step>> {
        let ordinals =
            std::iter::successors(Some(NonZeroUsize::MIN), |ordinal| ordinal.checked_add(1));
        std::iter::once(self.address_primary(phase, occurrence)).chain(
            ordinals
                .zip(&self.additional)
                .map(move |(ordinal, step)| step.at(phase, occurrence, ordinal)),
        )
    }
}

impl<Step> AdditionalStep<Step> {
    fn at(
        &self,
        phase: StepPhase,
        occurrence: PhaseOccurrence,
        ordinal: NonZeroUsize,
    ) -> AddressedStep<'_, Step> {
        AddressedStep {
            recorded: RecordedStep {
                phase,
                occurrence,
                position: RecordedStepPosition::Additional {
                    ordinal,
                    label: self.label,
                },
            },
            content: &self.content,
        }
    }
}

impl<'input> Deserialize<'input> for PhaseSteps<String> {
    fn deserialize<Decoder>(decoder: Decoder) -> Result<Self, Decoder::Error>
    where
        Decoder: Deserializer<'input>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SavedPhase {
            Legacy(String),
            Written {
                primary: String,
                additional: Vec<AdditionalStep<String>>,
            },
        }

        Ok(match SavedPhase::deserialize(decoder)? {
            SavedPhase::Legacy(primary) => Self::primary(primary),
            SavedPhase::Written {
                primary,
                additional,
            } => Self {
                primary,
                additional,
            },
        })
    }
}
