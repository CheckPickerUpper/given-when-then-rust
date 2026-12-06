//! The offline Changes page of a run comparison.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use askama::Template;
use askama::filters::Safe;
use given_when_then::expectation::AssertionIntent;
use given_when_then::scenario_catalog::{AddressedStep, ScenarioSteps, StepLabel};
use given_when_then::scenario_run::{NativeAssertion, NativeMark, ScenarioCase, StepAddress};
use serde_json::Value;

use super::code_frame::FramedPosition;
use super::report_html::{HtmlReportRefusal, callback_stack_html};
use super::report_text::{
    MAX_COMPARISON_CHARS, compact_value, native_matcher_text, runner_exit_text, time_text,
};
use super::run_comparison::{
    CaseDeclarationBody, CasePresence, ComparedCase, ComparedStepOutcome, ComparisonSide,
    DeclarationChange, MatcherEvidence, OutcomeDetail, RecordedCase, RunComparison, StatusChange,
};

#[derive(Template)]
#[template(path = "comparison_page.html")]
struct ComparisonPage<'comparison, 'report> {
    comparison: &'comparison RunComparison<'report>,
    groups: BTreeMap<ChangeGroup, Vec<CaseRow<'comparison, 'report>>>,
    changed: usize,
    unchanged: usize,
}

#[derive(Template)]
#[template(path = "comparison_go_assertions.html")]
struct GoComparisonAssertions<'report> {
    assertions: &'report [NativeAssertion<FramedPosition>],
}

fn native_assertions_html(
    assertions: &[NativeAssertion<FramedPosition>],
) -> Result<Safe<String>, askama::Error> {
    GoComparisonAssertions { assertions }.render().map(Safe)
}

fn compact_comparison_value(value: &str) -> String {
    compact_value(value, MAX_COMPARISON_CHARS)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StepAnnotation {
    Failed,
    Interrupted,
    Marked,
    NotReached,
    Unverified,
    None,
}

fn annotate_step(address: StepAddress, outcome: ComparedStepOutcome) -> StepAnnotation {
    match outcome {
        ComparedStepOutcome::BeforeGiven => StepAnnotation::NotReached,
        ComparedStepOutcome::Failed(failed) => match address.cmp(&failed.address()) {
            Ordering::Less => StepAnnotation::None,
            Ordering::Equal => StepAnnotation::Failed,
            Ordering::Greater => StepAnnotation::NotReached,
        },
        ComparedStepOutcome::Interrupted(interrupted) => {
            match address.cmp(&interrupted.address()) {
                Ordering::Equal => StepAnnotation::Interrupted,
                Ordering::Less | Ordering::Greater => StepAnnotation::None,
            }
        }
        ComparedStepOutcome::Marked(marked) => match address.cmp(&marked.address()) {
            Ordering::Less | Ordering::Greater => StepAnnotation::None,
            Ordering::Equal => StepAnnotation::Marked,
        },
        ComparedStepOutcome::Unresolved(_) => StepAnnotation::Unverified,
        ComparedStepOutcome::NoStepEvidence => StepAnnotation::None,
    }
}

fn compared_addresses(
    previous: Option<&ScenarioSteps>,
    current: Option<&ScenarioSteps>,
) -> BTreeSet<StepAddress> {
    previous
        .into_iter()
        .chain(current)
        .flat_map(ScenarioSteps::ordered)
        .map(|step| step.recorded.address())
        .collect()
}

fn compared_step(
    steps: Option<&ScenarioSteps>,
    address: StepAddress,
) -> Option<AddressedStep<'_, String>> {
    steps.and_then(|steps| steps.resolve_step(address).ok())
}

fn recorded_reason<'detail>(detail: &'detail OutcomeDetail<'_>) -> Option<&'detail str> {
    match detail {
        OutcomeDetail::Reason { reason } | OutcomeDetail::Interrupted { reason, .. } => {
            Some(reason)
        }
        OutcomeDetail::Matcher { .. }
        | OutcomeDetail::Panic { .. }
        | OutcomeDetail::StepFailure { .. }
        | OutcomeDetail::NoDetail {} => None,
    }
}

fn declared_skip_reason<'report>(case: &RecordedCase<'report>) -> Option<&'report str> {
    match &case.declaration.body {
        CaseDeclarationBody::ToDo => None,
        CaseDeclarationBody::Skipped { reason, .. } => Some(reason),
        CaseDeclarationBody::Written { skip_reason, .. } => *skip_reason,
    }
}

fn additional_skip_reason<'report>(
    reason: Option<&'report str>,
    detail: &OutcomeDetail<'_>,
) -> Option<&'report str> {
    reason.filter(|reason| Some(*reason) != recorded_reason(detail))
}

struct ComparedSkipReasons<'report> {
    previous: Option<&'report str>,
    current: Option<&'report str>,
}

fn compared_skip_reasons<'report>(
    previous: &RecordedCase<'report>,
    current: &RecordedCase<'report>,
) -> Option<ComparedSkipReasons<'report>> {
    let previous_reason = declared_skip_reason(previous);
    let current_reason = declared_skip_reason(current);
    if previous_reason != current_reason
        || additional_skip_reason(previous_reason, &previous.detail).is_some()
        || additional_skip_reason(current_reason, &current.detail).is_some()
    {
        return Some(ComparedSkipReasons {
            previous: previous_reason,
            current: current_reason,
        });
    }
    None
}

struct DeclarationSteps<'report> {
    concrete: &'report ScenarioSteps,
    template: &'report ScenarioSteps,
    values: Option<&'report Value>,
}

impl<'report> DeclarationSteps<'report> {
    fn concrete(&self) -> &'report ScenarioSteps {
        self.concrete
    }

    fn template(&self) -> &'report ScenarioSteps {
        self.template
    }

    fn distinct_template(&self) -> Option<&'report ScenarioSteps> {
        (self.template != self.concrete).then_some(self.template)
    }

    fn values(&self) -> Option<&'report Value> {
        self.values
    }
}

fn declaration_steps<'report>(
    body: &CaseDeclarationBody<'report>,
) -> Option<DeclarationSteps<'report>> {
    match body {
        CaseDeclarationBody::ToDo | CaseDeclarationBody::Skipped { .. } => None,
        CaseDeclarationBody::Written { steps, example, .. } => Some(DeclarationSteps {
            concrete: example.as_ref().map_or(*steps, |example| example.steps),
            template: steps,
            values: example.as_ref().map(|example| example.values),
        }),
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, strum::Display)]
enum ChangeGroup {
    #[strum(serialize = "Regressions")]
    Regressions,
    #[strum(serialize = "Newly verified")]
    NewlyVerified,
    #[strum(serialize = "Declaration changes")]
    DeclarationChanges,
    #[strum(serialize = "Other status changes")]
    StatusChanges,
    #[strum(serialize = "Added")]
    Added,
    #[strum(serialize = "Removed")]
    Removed,
    #[strum(serialize = "Unchanged")]
    Unchanged,
}

struct CaseRow<'comparison, 'report> {
    identity: ScenarioCase<&'report str>,
    title: &'report str,
    presence: &'comparison CasePresence<'report>,
}

impl<'comparison, 'report> CaseRow<'comparison, 'report> {
    fn previous(&self) -> Option<&'comparison RecordedCase<'report>> {
        match self.presence {
            CasePresence::Matched(matched) => Some(&matched.previous),
            CasePresence::Removed { previous } => Some(previous),
            CasePresence::Added { .. } => None,
        }
    }

    fn current(&self) -> Option<&'comparison RecordedCase<'report>> {
        match self.presence {
            CasePresence::Matched(matched) => Some(&matched.current),
            CasePresence::Added { current } => Some(current),
            CasePresence::Removed { .. } => None,
        }
    }

    fn previous_diagnostic(&self) -> Option<&'comparison RecordedCase<'report>> {
        let previous = self.previous()?;
        if self
            .current()
            .is_some_and(|current| previous.has_same_diagnostic(current))
        {
            return None;
        }
        Some(previous)
    }

    fn previous_steps_with_evidence(&self) -> Option<&'report ScenarioSteps> {
        match self.presence {
            CasePresence::Matched(matched) => match matched.declaration_change {
                DeclarationChange::Changed => None,
                DeclarationChange::Unchanged => match matched.previous.step_outcome() {
                    ComparedStepOutcome::NoStepEvidence => None,
                    ComparedStepOutcome::BeforeGiven
                    | ComparedStepOutcome::Failed(_)
                    | ComparedStepOutcome::Interrupted(_)
                    | ComparedStepOutcome::Marked(_)
                    | ComparedStepOutcome::Unresolved(_) => {
                        declaration_steps(&matched.previous.declaration.body)
                            .map(|declaration| declaration.concrete)
                            .filter(|steps| {
                                let previous = matched.previous.step_outcome();
                                let current = matched.current.step_outcome();
                                steps.ordered().any(|step| {
                                    let address = step.recorded.address();
                                    annotate_step(address, previous)
                                        != annotate_step(address, current)
                                })
                            })
                    }
                },
            },
            CasePresence::Added { .. } | CasePresence::Removed { .. } => None,
        }
    }
}

fn group_row<'comparison, 'report>(
    case: &'comparison ComparedCase<'report>,
) -> (ChangeGroup, CaseRow<'comparison, 'report>) {
    let (group, title) = match &case.presence {
        CasePresence::Added { current } => (ChangeGroup::Added, current.declaration.scenario),
        CasePresence::Removed { previous } => (ChangeGroup::Removed, previous.declaration.scenario),
        CasePresence::Matched(matched) => (
            matched_group(matched.status_change, matched.declaration_change),
            matched.current.declaration.scenario,
        ),
    };
    (
        group,
        CaseRow {
            identity: case.identity,
            title,
            presence: &case.presence,
        },
    )
}

fn matched_group(status: StatusChange, declaration: DeclarationChange) -> ChangeGroup {
    match (status, declaration) {
        (StatusChange::Regression, DeclarationChange::Changed | DeclarationChange::Unchanged) => {
            ChangeGroup::Regressions
        }
        (
            StatusChange::NewlyVerified,
            DeclarationChange::Changed | DeclarationChange::Unchanged,
        ) => ChangeGroup::NewlyVerified,
        (StatusChange::Changed | StatusChange::Unchanged, DeclarationChange::Changed) => {
            ChangeGroup::DeclarationChanges
        }
        (StatusChange::Changed, DeclarationChange::Unchanged) => ChangeGroup::StatusChanges,
        (StatusChange::Unchanged, DeclarationChange::Unchanged) => ChangeGroup::Unchanged,
    }
}

/// Renders a standalone Changes page for the comparison.
///
/// # Errors
/// Returns the template rendering error.
pub fn render_comparison_html(comparison: &RunComparison<'_>) -> Result<String, HtmlReportRefusal> {
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for case in &comparison.cases {
        let (group, row) = group_row(case);
        groups.entry(group).or_default().push(row);
    }
    let unchanged = groups.get(&ChangeGroup::Unchanged).map_or(0, Vec::len);
    ComparisonPage {
        comparison,
        groups,
        changed: comparison.cases.len() - unchanged,
        unchanged,
    }
    .render()
    .map_err(HtmlReportRefusal::Render)
}
