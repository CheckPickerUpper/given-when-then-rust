//! Whether each selected scenario case has a readable attempt.

use given_when_then::scenario_run::ScenarioCase;

use super::run_report::{
    CaseOutcome, IncompleteReason, LocatedCase, LocatedCaseKind, RunReport, scenario_case,
};

/// The selected cases whose results the report can or cannot read.
#[derive(Debug)]
pub enum SelectedResults<'report> {
    Complete,
    Incomplete {
        first: ScenarioCase<&'report str>,
        remaining: Vec<ScenarioCase<&'report str>>,
    },
}

impl RunReport {
    /// Identifies positively selected cases with no readable attempt, in report order.
    #[must_use]
    pub fn check_selected_results(&self) -> SelectedResults<'_> {
        let located = self.located_cases();
        let mut incomplete = located.iter().filter_map(missing_selected_case);
        let Some(first) = incomplete.next() else {
            return SelectedResults::Complete;
        };
        SelectedResults::Incomplete {
            first,
            remaining: incomplete.collect(),
        }
    }
}

fn missing_selected_case<'report>(
    located: &LocatedCase<'report>,
) -> Option<ScenarioCase<&'report str>> {
    let case = match located.case {
        LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => return None,
        LocatedCaseKind::Written { case, .. } => case,
    };
    match &case.report_case().outcome {
        CaseOutcome::IncompleteRetry { .. } => {
            Some(scenario_case(&located.place.scenario.behavior, &case))
        }
        CaseOutcome::Incomplete {
            reason, attempts, ..
        } => match (reason, attempts.as_slice()) {
            (
                IncompleteReason::MissingResult
                | IncompleteReason::UnreadableResults
                | IncompleteReason::NativeTestNotStarted
                | IncompleteReason::ModuleLoadFailed { .. }
                | IncompleteReason::GoPackageCouldNotStart { .. }
                | IncompleteReason::GoRetrySkipped { .. }
                | IncompleteReason::GleamRetryMissing { .. }
                | IncompleteReason::OdinRetryMissing { .. }
                | IncompleteReason::NativeTestUnbound { .. }
                | IncompleteReason::NativeTestUnfinished { .. }
                | IncompleteReason::NativeTestInterrupted { .. }
                | IncompleteReason::NativePassWithoutCompletedSteps { .. },
                [],
            ) => Some(scenario_case(&located.place.scenario.behavior, &case)),
            (
                IncompleteReason::MissingResult
                | IncompleteReason::UnreadableResults
                | IncompleteReason::NativeTestNotStarted
                | IncompleteReason::ModuleLoadFailed { .. }
                | IncompleteReason::GoPackageCouldNotStart { .. }
                | IncompleteReason::GoRetrySkipped { .. }
                | IncompleteReason::GleamRetryMissing { .. }
                | IncompleteReason::OdinRetryMissing { .. }
                | IncompleteReason::NativeTestUnbound { .. }
                | IncompleteReason::NativeTestUnfinished { .. }
                | IncompleteReason::NativeTestInterrupted { .. }
                | IncompleteReason::NativePassWithoutCompletedSteps { .. },
                [_, ..],
            )
            | (
                IncompleteReason::MissingTestSelection
                | IncompleteReason::ResultForExcludedTest { .. }
                | IncompleteReason::AttemptOrder { .. },
                _,
            ) => None,
        },
        CaseOutcome::Ran { .. }
        | CaseOutcome::RejectedFlaky { .. }
        | CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::NativeSkipped { .. } => None,
    }
}
