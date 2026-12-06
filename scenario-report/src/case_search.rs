//! The declared text a case's search terms can match.

use given_when_then::scenario_catalog::Tag;

use super::report_text::example_values_text;
use super::run_report::{
    CasePlace, CaseSection, LocatedCaseKind, SkippedCaseDeclaration, WrittenCase, case_steps,
};

pub(super) fn case_search_text(place: &CasePlace<'_>, case: &LocatedCaseKind<'_>) -> String {
    let mut parts = vec![place.feature];
    match place.section {
        CaseSection::Feature => (),
        CaseSection::Rule { name } => parts.push(name),
    }
    parts.push(&place.scenario.sentence);
    parts.extend(place.scenario.tags.iter().map(Tag::as_str));
    match case {
        LocatedCaseKind::ToDo => parts.join(" "),
        LocatedCaseKind::Skipped { case, .. } => match &case.declaration {
            SkippedCaseDeclaration::Single => parts.join(" "),
            SkippedCaseDeclaration::Example { key, values } => {
                parts.push(key);
                format!("{} {}", parts.join(" "), example_values_text(values))
            }
        },
        LocatedCaseKind::Written { written, case } => {
            let steps = case_steps(written, *case);
            parts.extend(steps.ordered().map(|step| step.content.as_str()));
            match case {
                WrittenCase::Single { .. } => parts.join(" "),
                WrittenCase::Example { example } => {
                    parts.push(&example.key);
                    format!(
                        "{} {}",
                        parts.join(" "),
                        example_values_text(&example.values)
                    )
                }
            }
        }
    }
}
