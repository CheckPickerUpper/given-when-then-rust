use std::borrow::Cow;
use std::fmt;

use given_when_then::scenario_run::ScenarioCase;
use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value};
use thiserror::Error;

use crate::provenance_wire::RunnerExit;
use crate::report_queries::{ScenarioLocation, StatusKind};
use crate::report_wire::{
    AssertionFailure, InterruptedStepTrace, ReportRun, WireScenarioSteps, WireStepRef,
};
use crate::source_frame::SourcePosition;

pub(crate) const COMPARISON_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
pub(crate) struct RunComparison<'report> {
    pub(crate) schema_version: u32,
    pub(crate) previous: ComparedRun<'report>,
    pub(crate) current: ComparedRun<'report>,
    pub(crate) cases: Vec<ComparedCase<'report>>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct ComparedRun<'report> {
    pub(crate) id: &'report str,
    pub(crate) started_at: Timestamp,
    pub(crate) exit: RunnerExit,
}

impl<'report> From<&'report ReportRun> for ComparedRun<'report> {
    fn from(run: &'report ReportRun) -> Self {
        Self {
            id: run.id.as_str(),
            started_at: run.started_at,
            exit: run.exit,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ComparedCase<'report> {
    pub(crate) identity: ScenarioCase<String>,
    #[serde(flatten)]
    pub(crate) presence: CasePresence<'report>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "presence", rename_all = "snake_case")]
pub(crate) enum CasePresence<'report> {
    Matched(Box<MatchedCase<'report>>),
    Added { current: RecordedCase<'report> },
    Removed { previous: RecordedCase<'report> },
}

#[derive(Debug, Serialize)]
pub(crate) struct MatchedCase<'report> {
    pub(crate) previous: RecordedCase<'report>,
    pub(crate) current: RecordedCase<'report>,
    pub(crate) status_change: StatusChange,
    pub(crate) declaration_change: DeclarationChange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StatusChange {
    Regression,
    NewlyPassing,
    Changed,
    Unchanged,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeclarationChange {
    Changed,
    Unchanged,
}

#[derive(Debug, Serialize)]
pub(crate) struct RecordedCase<'report> {
    pub(crate) declaration: CaseDeclaration<'report>,
    pub(crate) status: StatusKind,
    #[serde(flatten)]
    pub(crate) detail: OutcomeDetail<'report>,
    #[serde(flatten)]
    pub(crate) evidence: ComparedEvidence<'report>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ComparedEvidence<'report> {
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub(crate) assertions: &'report [AssertionFailure],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<&'report str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) trace: Option<&'report InterruptedStepTrace>,
}

#[must_use]
pub(crate) fn empty_compared_evidence<'report>() -> ComparedEvidence<'report> {
    ComparedEvidence {
        assertions: &[],
        output: None,
        trace: None,
    }
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum OutcomeDetail<'report> {
    Matcher {
        expectation: MatcherEvidence<'report>,
    },
    Panic {
        panic_step: Option<WireStepRef>,
        message: &'report str,
    },
    StepFailure {
        failed_step: WireStepRef,
        #[serde(skip_serializing_if = "Option::is_none")]
        step_declaration: Option<&'report SourcePosition>,
    },
    Interrupted {
        interrupted_step: Option<WireStepRef>,
        reason: Cow<'report, str>,
    },
    Reason {
        reason: Cow<'report, str>,
    },
    NoDetail {},
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum MatcherEvidence<'report> {
    Mismatch {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
    },
    Refused {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
        reason: &'report str,
    },
    ExpectedFailure {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<&'report str>,
    },
    UnexpectedPass {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
        #[serde(skip_serializing_if = "Option::is_none")]
        because: Option<&'report str>,
    },
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct CaseDeclaration<'report> {
    pub(crate) feature: &'report str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rule: Option<&'report str>,
    pub(crate) scenario: &'report str,
    pub(crate) body: CaseDeclarationBody<'report>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CaseDeclarationBody<'report> {
    ToDo,
    Written {
        steps: &'report WireScenarioSteps,
        #[serde(skip_serializing_if = "Option::is_none")]
        example: Option<ExampleDeclaration<'report>>,
    },
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ExampleDeclaration<'report> {
    pub(crate) steps: &'report WireScenarioSteps,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) values: Option<&'report Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, strum::Display)]
pub(crate) enum ComparisonSide {
    #[strum(serialize = "previous")]
    Previous,
    #[strum(serialize = "current")]
    Current,
}

#[derive(Debug)]
pub(crate) struct ComparedEntry {
    pub(crate) number: usize,
    pub(crate) location: ScenarioLocation,
}

impl fmt::Display for ComparedEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.number, self.location)
    }
}

#[derive(Debug, Error)]
#[error("The {side} report repeats case {identity} at entries {first} and {second}")]
pub(crate) struct DuplicateComparisonCase {
    pub(crate) side: ComparisonSide,
    pub(crate) identity: ScenarioCase<String>,
    pub(crate) first: Box<ComparedEntry>,
    pub(crate) second: Box<ComparedEntry>,
}
