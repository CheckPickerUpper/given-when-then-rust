use std::fmt;
use std::num::NonZeroUsize;

use given_when_then::scenario_run::ScenarioCase;
use serde::{Deserialize, Serialize};

use crate::report_wire::{
    AssertionFailure, AttemptFailure, AttemptOutput, AttemptResult, CaseAttempt, FlakyRejection,
    InterruptedStepTrace, ReportAttemptSequence, ReportCase, ReportCaseOutcome, ReportCaseSet,
    ReportExampleCase, ReportFeatureSection, ReportScenario, ReportScenarioBody,
    ReportScenarioCases, RunReport, WireScenarioSteps, WireStepRef,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StatusKind {
    Failed,
    UnexpectedPass,
    Incomplete,
    NotYetProven,
    Passed,
    NotRun,
    ToDo,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OpenDecision {
    Open,
    Skip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StatusDescriptor {
    pub(crate) kind: StatusKind,
    pub(crate) singular: &'static str,
    pub(crate) plural: &'static str,
    pub(crate) opens_on_failure: OpenDecision,
}

pub(crate) const STATUS_ORDER: [StatusDescriptor; 7] = [
    StatusDescriptor {
        kind: StatusKind::Failed,
        singular: "failed",
        plural: "failed",
        opens_on_failure: OpenDecision::Open,
    },
    StatusDescriptor {
        kind: StatusKind::UnexpectedPass,
        singular: "unexpected pass",
        plural: "unexpected passes",
        opens_on_failure: OpenDecision::Open,
    },
    StatusDescriptor {
        kind: StatusKind::Incomplete,
        singular: "incomplete",
        plural: "incomplete",
        opens_on_failure: OpenDecision::Open,
    },
    StatusDescriptor {
        kind: StatusKind::NotYetProven,
        singular: "not yet proven",
        plural: "not yet proven",
        opens_on_failure: OpenDecision::Skip,
    },
    StatusDescriptor {
        kind: StatusKind::Passed,
        singular: "passed",
        plural: "passed",
        opens_on_failure: OpenDecision::Skip,
    },
    StatusDescriptor {
        kind: StatusKind::NotRun,
        singular: "not run",
        plural: "not run",
        opens_on_failure: OpenDecision::Skip,
    },
    StatusDescriptor {
        kind: StatusKind::ToDo,
        singular: "to do",
        plural: "to do",
        opens_on_failure: OpenDecision::Skip,
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StatusCount {
    pub(crate) descriptor: &'static StatusDescriptor,
    pub(crate) cases: NonZeroUsize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RunResult {
    NoScenarios,
    Cases { worst: StatusCount },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CaseSection<'report> {
    Feature,
    Rule { name: &'report str },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CasePlace<'report> {
    pub(crate) feature: &'report str,
    pub(crate) section: CaseSection<'report>,
    pub(crate) scenario: &'report ReportScenario,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ScenarioLocation {
    pub(crate) feature: String,
    pub(crate) rule: Option<String>,
    pub(crate) scenario: String,
}

impl fmt::Display for ScenarioLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Feature {:?}", self.feature)?;
        if let Some(rule) = &self.rule {
            write!(formatter, " / Rule {rule:?}")?;
        }
        write!(formatter, " / {:?}", self.scenario)
    }
}

#[must_use]
pub(crate) fn place_location(place: &CasePlace<'_>) -> ScenarioLocation {
    let rule = match place.section {
        CaseSection::Feature => None,
        CaseSection::Rule { name } => Some(name.to_owned()),
    };
    ScenarioLocation {
        feature: place.feature.to_owned(),
        rule,
        scenario: place.scenario.sentence.clone(),
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum WrittenCase<'report> {
    Single { case: &'report ReportCase },
    Example { example: &'report ReportExampleCase },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LocatedCaseKind<'report> {
    ToDo,
    Written {
        written: &'report ReportScenarioCases,
        case: WrittenCase<'report>,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LocatedCase<'report> {
    pub(crate) place: CasePlace<'report>,
    pub(crate) case: LocatedCaseKind<'report>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CasePass {
    NoEarlierFailure,
    Recovered { failed_attempts: NonZeroUsize },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CaseFailure<'report> {
    Attempt {
        attempt: &'report CaseAttempt,
        failure: &'report AttemptFailure,
    },
    RejectedFlaky {
        rejection: &'report FlakyRejection,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CaseStatus<'report> {
    Failed {
        failure: CaseFailure<'report>,
    },
    UnexpectedPass {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
        because: Option<&'report str>,
    },
    Incomplete {
        summary: &'report str,
        output: Option<&'report AttemptOutput>,
        trace: Option<&'report InterruptedStepTrace>,
    },
    NotYetProven {
        step: WireStepRef,
        assertion: &'report AssertionFailure,
        because: Option<&'report str>,
    },
    Passed {
        pass: CasePass,
    },
    NotRun {
        summary: &'report str,
    },
    ToDo,
}

#[must_use]
pub(crate) fn status_kind(status: &CaseStatus<'_>) -> StatusKind {
    match status {
        CaseStatus::Failed { .. } => StatusKind::Failed,
        CaseStatus::UnexpectedPass { .. } => StatusKind::UnexpectedPass,
        CaseStatus::Incomplete { .. } => StatusKind::Incomplete,
        CaseStatus::NotYetProven { .. } => StatusKind::NotYetProven,
        CaseStatus::Passed { .. } => StatusKind::Passed,
        CaseStatus::NotRun { .. } => StatusKind::NotRun,
        CaseStatus::ToDo => StatusKind::ToDo,
    }
}

#[must_use]
pub(crate) fn written_report_case(case: WrittenCase<'_>) -> &ReportCase {
    match case {
        WrittenCase::Single { case } => case,
        WrittenCase::Example { example } => &example.case,
    }
}

#[must_use]
pub(crate) fn case_steps<'report>(
    written: &'report ReportScenarioCases,
    case: WrittenCase<'report>,
) -> &'report WireScenarioSteps {
    match case {
        WrittenCase::Single { .. } => &written.steps,
        WrittenCase::Example { example } => &example.steps,
    }
}

#[must_use]
pub(crate) fn located_case_address(located: &LocatedCase<'_>) -> ScenarioCase<String> {
    match located.case {
        LocatedCaseKind::ToDo
        | LocatedCaseKind::Written {
            case: WrittenCase::Single { .. },
            ..
        } => ScenarioCase::Single {
            behavior: located.place.scenario.behavior.clone(),
        },
        LocatedCaseKind::Written {
            case: WrittenCase::Example { example },
            ..
        } => ScenarioCase::Example {
            behavior: located.place.scenario.behavior.clone(),
            key: example.key.clone(),
        },
    }
}

#[must_use]
pub(crate) fn located_case_status<'report>(located: &LocatedCase<'report>) -> CaseStatus<'report> {
    match located.case {
        LocatedCaseKind::ToDo => CaseStatus::ToDo,
        LocatedCaseKind::Written { case, .. } => outcome_status(&written_report_case(case).outcome),
    }
}

fn outcome_status(outcome: &ReportCaseOutcome) -> CaseStatus<'_> {
    match outcome {
        ReportCaseOutcome::NotRun { summary, .. } => CaseStatus::NotRun {
            summary: summary.as_str(),
        },
        ReportCaseOutcome::Incomplete {
            summary,
            output,
            trace,
            ..
        } => CaseStatus::Incomplete {
            summary: summary.as_str(),
            output: output.as_ref(),
            trace: trace.as_ref(),
        },
        ReportCaseOutcome::Ran {
            flaky_rejection: Some(rejection),
            ..
        } => CaseStatus::Failed {
            failure: CaseFailure::RejectedFlaky { rejection },
        },
        ReportCaseOutcome::Ran {
            attempts,
            flaky_rejection: None,
        } => ran_attempt_status(attempts),
    }
}

fn ran_attempt_status(attempts: &ReportAttemptSequence) -> CaseStatus<'_> {
    let latest = &attempts.latest;
    match &latest.result {
        AttemptResult::Passed => CaseStatus::Passed {
            pass: case_pass(&attempts.earlier),
        },
        AttemptResult::NotYetProven {
            step,
            assertion,
            because,
        } => CaseStatus::NotYetProven {
            step: *step,
            assertion,
            because: because.as_deref(),
        },
        AttemptResult::UnexpectedPass {
            step,
            assertion,
            because,
        } => CaseStatus::UnexpectedPass {
            step: *step,
            assertion,
            because: because.as_deref(),
        },
        AttemptResult::Failed { failure } => CaseStatus::Failed {
            failure: CaseFailure::Attempt {
                attempt: latest,
                failure,
            },
        },
    }
}

fn case_pass(earlier: &[CaseAttempt]) -> CasePass {
    let mut failed_attempts = 0_usize;
    for attempt in earlier {
        match attempt.result {
            AttemptResult::Failed { .. } | AttemptResult::UnexpectedPass { .. } => {
                failed_attempts += 1;
            }
            AttemptResult::Passed | AttemptResult::NotYetProven { .. } => {}
        }
    }
    match NonZeroUsize::new(failed_attempts) {
        Some(failed_attempts) => CasePass::Recovered { failed_attempts },
        None => CasePass::NoEarlierFailure,
    }
}

#[must_use]
pub(crate) fn report_located_cases(report: &RunReport) -> Vec<LocatedCase<'_>> {
    let mut located = Vec::new();
    for feature in &report.features {
        for section in &feature.sections {
            match section {
                ReportFeatureSection::Scenario { scenario } => {
                    append_scenario_cases(
                        CasePlace {
                            feature: feature.name.as_str(),
                            section: CaseSection::Feature,
                            scenario,
                        },
                        &mut located,
                    );
                }
                ReportFeatureSection::Rule { name, scenarios } => {
                    let rule_section = CaseSection::Rule {
                        name: name.as_str(),
                    };
                    for scenario in scenarios {
                        append_scenario_cases(
                            CasePlace {
                                feature: feature.name.as_str(),
                                section: rule_section,
                                scenario,
                            },
                            &mut located,
                        );
                    }
                }
            }
        }
    }
    located
}

fn append_scenario_cases<'report>(
    place: CasePlace<'report>,
    output: &mut Vec<LocatedCase<'report>>,
) {
    match &place.scenario.body {
        ReportScenarioBody::ToDo => {
            output.push(LocatedCase {
                place,
                case: LocatedCaseKind::ToDo,
            });
        }
        ReportScenarioBody::Cases(written) => match &written.cases {
            ReportCaseSet::Single { case } => {
                output.push(LocatedCase {
                    place,
                    case: LocatedCaseKind::Written {
                        written,
                        case: WrittenCase::Single { case },
                    },
                });
            }
            ReportCaseSet::Examples { rows } => {
                for example in rows {
                    output.push(LocatedCase {
                        place,
                        case: LocatedCaseKind::Written {
                            written,
                            case: WrittenCase::Example { example },
                        },
                    });
                }
            }
        },
    }
}

#[must_use]
pub(crate) fn report_status_counts(report: &RunReport) -> Vec<StatusCount> {
    let statuses: Vec<StatusKind> = report_located_cases(report)
        .iter()
        .map(|located| status_kind(&located_case_status(located)))
        .collect();
    let mut counts = Vec::new();
    for descriptor in &STATUS_ORDER {
        let matched = statuses
            .iter()
            .filter(|&&found| found == descriptor.kind)
            .count();
        if let Some(cases) = NonZeroUsize::new(matched) {
            counts.push(StatusCount { descriptor, cases });
        }
    }
    counts
}

#[must_use]
pub(crate) fn report_run_result(report: &RunReport) -> RunResult {
    let counts = report_status_counts(report);
    match counts.first() {
        Some(&worst) => RunResult::Cases { worst },
        None => RunResult::NoScenarios,
    }
}

#[must_use]
pub(crate) fn report_incomplete_cases(report: &RunReport) -> Vec<(ScenarioCase<String>, &str)> {
    report_located_cases(report)
        .into_iter()
        .filter_map(|located| match located_case_status(&located) {
            CaseStatus::Incomplete { summary, .. } => {
                Some((located_case_address(&located), summary))
            }
            CaseStatus::Failed { .. }
            | CaseStatus::UnexpectedPass { .. }
            | CaseStatus::NotYetProven { .. }
            | CaseStatus::Passed { .. }
            | CaseStatus::NotRun { .. }
            | CaseStatus::ToDo => None,
        })
        .collect()
}
