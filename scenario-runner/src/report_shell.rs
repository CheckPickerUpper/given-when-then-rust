use serde::Serialize;
use thiserror::Error;

use crate::comparison_types::RunComparison;
use crate::report_wire::RunReport;

const REPORT_SHELL: &str = include_str!("../assets/report-shell.html");
const REPORT_PLACEHOLDER: &str = "__GWT_REPORT_JSON__";
const COMPARISON_SHELL: &str = include_str!("../assets/comparison-shell.html");
const COMPARISON_PLACEHOLDER: &str = "__GWT_COMPARISON_JSON__";

#[derive(Debug, Error)]
pub(crate) enum ShellRenderRefusal {
    #[error("Cannot encode {document} JSON for the HTML report shell: {source}")]
    EncodeJson {
        document: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("Embedded {document} shell is missing placeholder {placeholder}")]
    MissingPlaceholder {
        document: &'static str,
        placeholder: &'static str,
    },
    #[error("Embedded {document} shell contains placeholder {placeholder} more than once")]
    DuplicatePlaceholder {
        document: &'static str,
        placeholder: &'static str,
    },
}

struct ShellTemplate {
    document: &'static str,
    shell: &'static str,
    placeholder: &'static str,
}

const REPORT_TEMPLATE: ShellTemplate = ShellTemplate {
    document: "report",
    shell: REPORT_SHELL,
    placeholder: REPORT_PLACEHOLDER,
};

const COMPARISON_TEMPLATE: ShellTemplate = ShellTemplate {
    document: "comparison",
    shell: COMPARISON_SHELL,
    placeholder: COMPARISON_PLACEHOLDER,
};

pub(crate) fn render_report_html(report: &RunReport) -> Result<String, ShellRenderRefusal> {
    render_shell_document(&REPORT_TEMPLATE, report)
}

pub(crate) fn render_comparison_html(
    comparison: &RunComparison<'_>,
) -> Result<String, ShellRenderRefusal> {
    render_shell_document(&COMPARISON_TEMPLATE, comparison)
}

fn render_shell_document<Payload: Serialize>(
    template: &ShellTemplate,
    payload: &Payload,
) -> Result<String, ShellRenderRefusal> {
    let raw_json =
        serde_json::to_string(payload).map_err(|source| ShellRenderRefusal::EncodeJson {
            document: template.document,
            source,
        })?;
    let escaped_json = escape_json_for_script(&raw_json);
    splice_shell_json(template, &escaped_json)
}

fn escape_json_for_script(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for character in json.chars() {
        match character {
            '<' => escaped.push_str("\\u003c"),
            '\u{2028}' => escaped.push_str("\\u2028"),
            '\u{2029}' => escaped.push_str("\\u2029"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn splice_shell_json(
    template: &ShellTemplate,
    escaped_json: &str,
) -> Result<String, ShellRenderRefusal> {
    let Some((before, after)) = template.shell.split_once(template.placeholder) else {
        return Err(ShellRenderRefusal::MissingPlaceholder {
            document: template.document,
            placeholder: template.placeholder,
        });
    };
    if after.contains(template.placeholder) {
        return Err(ShellRenderRefusal::DuplicatePlaceholder {
            document: template.document,
            placeholder: template.placeholder,
        });
    }
    let mut html = String::with_capacity(before.len() + escaped_json.len() + after.len());
    html.push_str(before);
    html.push_str(escaped_json);
    html.push_str(after);
    Ok(html)
}
