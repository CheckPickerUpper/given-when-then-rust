use thiserror::Error;

use crate::report_queries::{StatusCount, report_status_counts};
use crate::report_wire::RunReport;

#[derive(Debug, Error)]
#[error("Cannot quote shell argument {argument:?}: {source}")]
pub(crate) struct ShellWordRefusal {
    pub(crate) argument: String,
    #[source]
    pub(crate) source: shlex::QuoteError,
}

pub(crate) fn shell_command_line<'word>(
    words: impl IntoIterator<Item = &'word str>,
) -> Result<String, ShellWordRefusal> {
    let words = words
        .into_iter()
        .map(|word| {
            shlex::try_quote(word).map_err(|source| ShellWordRefusal {
                argument: word.to_owned(),
                source,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(words.join(" "))
}

#[must_use]
pub(crate) fn verdict_text(report: &RunReport) -> String {
    let counts = report_status_counts(report);
    if counts.is_empty() {
        if let Some(empty_verdict) = &report.run.empty_verdict {
            return empty_verdict.clone();
        }
        return "0 cases".to_owned();
    }
    let total: usize = counts.iter().map(|count| count.cases.get()).sum();
    let cases = match total {
        1 => "1 case".to_owned(),
        _ => format!("{total} cases"),
    };
    let statuses: Vec<String> = counts.iter().map(status_count_text).collect();
    format!("{cases}: {}", statuses.join(", "))
}

fn status_count_text(count: &StatusCount) -> String {
    match count.cases.get() {
        1 => format!("1 {}", count.descriptor.singular),
        cases => format!("{cases} {}", count.descriptor.plural),
    }
}
