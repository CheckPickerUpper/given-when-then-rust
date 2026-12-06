//! Stack evidence supplied by the native runner for an interrupted callback.

use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};

/// Whether the runner supplied a stack for this step.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "trace", rename_all = "snake_case")]
pub enum NativeStepTrace<Position> {
    #[default]
    NotRecorded,
    Observed(Box<InterruptedStepTrace<Position>>),
}

impl<Position> NativeStepTrace<Position> {
    #[must_use]
    pub fn is_not_recorded(&self) -> bool {
        match self {
            Self::NotRecorded => true,
            Self::Observed(_) => false,
        }
    }

    #[must_use]
    pub fn observed(&self) -> Option<&InterruptedStepTrace<Position>> {
        match self {
            Self::NotRecorded => None,
            Self::Observed(trace) => Some(trace),
        }
    }

    pub(super) fn map_position<Next>(
        self,
        map: impl FnMut(Position) -> Next,
    ) -> NativeStepTrace<Next> {
        match self {
            Self::NotRecorded => NativeStepTrace::NotRecorded,
            Self::Observed(trace) => NativeStepTrace::Observed(Box::new(trace.map_position(map))),
        }
    }
}

/// A stack the runner observed. The event size limit may omit every frame.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InterruptedStepTrace<Position> {
    /// The retained frames, innermost first.
    Retained {
        first: InterruptedStepFrame<Position>,
        callers: Vec<InterruptedStepFrame<Position>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        omitted_frames: Option<NonZeroUsize>,
    },
    FullyOmitted {
        omitted_frames: NonZeroUsize,
    },
}

impl<Position> InterruptedStepTrace<Position> {
    pub fn frames(&self) -> impl Iterator<Item = &InterruptedStepFrame<Position>> {
        let (first, callers) = match self {
            Self::Retained { first, callers, .. } => (Some(first), callers.as_slice()),
            Self::FullyOmitted { .. } => (None, &[][..]),
        };
        first.into_iter().chain(callers)
    }

    #[must_use]
    pub fn omitted_frames(&self) -> Option<NonZeroUsize> {
        match self {
            Self::Retained { omitted_frames, .. } => *omitted_frames,
            Self::FullyOmitted { omitted_frames } => Some(*omitted_frames),
        }
    }

    pub fn map_position<Next>(
        self,
        mut map: impl FnMut(Position) -> Next,
    ) -> InterruptedStepTrace<Next> {
        let mut frame = |frame: InterruptedStepFrame<Position>| InterruptedStepFrame {
            function: frame.function,
            location: map(frame.location),
        };
        match self {
            Self::Retained {
                first,
                callers,
                omitted_frames,
            } => InterruptedStepTrace::Retained {
                first: frame(first),
                callers: callers.into_iter().map(frame).collect(),
                omitted_frames,
            },
            Self::FullyOmitted { omitted_frames } => {
                InterruptedStepTrace::FullyOmitted { omitted_frames }
            }
        }
    }
}

/// The native function and location of one observed frame.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InterruptedStepFrame<Position> {
    pub function: String,
    pub location: Position,
}
