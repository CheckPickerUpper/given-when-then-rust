//! Counts and the initial disclosure state of a group of report cases.

use given_when_then::scenario_catalog::{Feature, FeatureSection};

use super::run_report::{
    ReportExampleCase, ReportScenario, StatusCount, StatusKind, case_status_counts,
};

#[derive(Clone, Copy)]
pub(super) enum CaseGroup<'report> {
    Feature(&'report Feature<ReportScenario>),
    Rule(&'report [ReportScenario]),
    Examples(&'report [ReportExampleCase]),
}

pub(super) enum GroupDisclosure {
    Open,
    Closed,
}

pub(super) struct GroupSummary {
    pub(super) counts: Vec<StatusCount>,
}

impl GroupSummary {
    pub(super) fn disclosure(&self) -> GroupDisclosure {
        match self.counts.first().map(|count| count.kind) {
            Some(StatusKind::Failed | StatusKind::UnexpectedPass | StatusKind::Incomplete) => {
                GroupDisclosure::Open
            }
            Some(
                StatusKind::NotYetProven
                | StatusKind::Passed
                | StatusKind::NotRun
                | StatusKind::ToDo,
            )
            | None => GroupDisclosure::Closed,
        }
    }
}

pub(super) fn group_summary(group: CaseGroup<'_>) -> GroupSummary {
    let kinds = match group {
        CaseGroup::Feature(feature) => {
            scenario_statuses(feature.sections.iter().flat_map(|section| match section {
                FeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
                FeatureSection::Rule { scenarios, .. } => scenarios.as_slice(),
            }))
        }
        CaseGroup::Rule(scenarios) => scenario_statuses(scenarios.iter()),
        CaseGroup::Examples(rows) => rows
            .iter()
            .map(|row| StatusKind::from(row.case.outcome.status::<std::convert::Infallible>()))
            .collect(),
    };
    GroupSummary {
        counts: case_status_counts(kinds),
    }
}

fn scenario_statuses<'report>(
    scenarios: impl Iterator<Item = &'report ReportScenario>,
) -> Vec<StatusKind> {
    scenarios
        .flat_map(ReportScenario::cases)
        .map(|case| StatusKind::from(case.status()))
        .collect()
}
