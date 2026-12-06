//! Group report problems by their enclosing scenario.

use std::borrow::Cow;

use super::report_text::{case_path_text, readable_name, section_path_text};
use super::run_report::{CasePlace, CaseProblem, ProblemKind, WrittenCase};

/// Problems that share the same enclosing scenario, ready to render as one section.
pub(super) struct ProblemGroup<'a> {
    pub(super) header: ProblemGroupHeader<'a>,
    pub(super) items: Vec<ProblemItem<'a>>,
}

pub(super) fn problem_group_count(group: &ProblemGroup<'_>) -> String {
    let count = group.items.len();
    let failures = group.items.iter().all(|item| match item.problem.problem {
        ProblemKind::Failed { .. } => true,
        ProblemKind::UnexpectedPass { .. } | ProblemKind::Incomplete { .. } => false,
    });
    if failures {
        return format!("{count} failures");
    }
    format!("{count} problems")
}

/// The shared heading shown above a scenario's problem rows.
pub(super) enum ProblemGroupHeader<'a> {
    /// One failing or incomplete case in this scenario.
    Single { path: String },
    /// Two or more failing or incomplete example rows in the same scenario.
    MultipleExamples {
        container_path: String,
        scenario_sentence: &'a str,
    },
}

/// One failing or incomplete case ready to render as a compact disclosure row.
pub(super) struct ProblemItem<'a> {
    pub(super) problem: &'a CaseProblem<'a>,
    pub(super) title: Cow<'a, str>,
}

struct ScenarioBucket<'a> {
    place: CasePlace<'a>,
    first: ProblemItem<'a>,
    rest: Vec<ProblemItem<'a>>,
}

/// Groups problems by their enclosing scenario in first-seen report order.
#[must_use]
pub(super) fn group_problems<'a>(problems: &'a [CaseProblem<'a>]) -> Vec<ProblemGroup<'a>> {
    let mut buckets: Vec<ScenarioBucket<'a>> = Vec::new();
    for problem in problems {
        let item = build_problem_item(problem);
        match buckets
            .iter_mut()
            .find(|bucket| std::ptr::eq(bucket.place.scenario, problem.place.scenario))
        {
            Some(bucket) => bucket.rest.push(item),
            None => buckets.push(ScenarioBucket {
                place: problem.place,
                first: item,
                rest: Vec::new(),
            }),
        }
    }
    buckets.into_iter().map(into_problem_group).collect()
}

fn into_problem_group(bucket: ScenarioBucket<'_>) -> ProblemGroup<'_> {
    let header = group_header(&bucket.place, bucket.first.problem.case, &bucket.rest);
    let items = std::iter::once(bucket.first).chain(bucket.rest).collect();
    ProblemGroup { header, items }
}

fn group_header<'a>(
    place: &CasePlace<'a>,
    first_case: WrittenCase<'a>,
    rest: &[ProblemItem<'a>],
) -> ProblemGroupHeader<'a> {
    match (first_case, rest.is_empty()) {
        (WrittenCase::Single { .. }, _) => ProblemGroupHeader::Single {
            path: section_path_text(place),
        },
        (WrittenCase::Example { .. }, true) => ProblemGroupHeader::Single {
            path: case_path_text(place),
        },
        (WrittenCase::Example { .. }, false) => ProblemGroupHeader::MultipleExamples {
            container_path: section_path_text(place),
            scenario_sentence: place.scenario.sentence.as_str(),
        },
    }
}

fn build_problem_item<'a>(problem: &'a CaseProblem<'a>) -> ProblemItem<'a> {
    let title = match problem.case {
        WrittenCase::Single { .. } => Cow::Borrowed(problem.place.scenario.sentence.as_str()),
        WrittenCase::Example { example } => Cow::Owned(readable_name(&example.key)),
    };
    ProblemItem { problem, title }
}
