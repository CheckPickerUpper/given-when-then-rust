use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::ScenarioCase;
use thiserror::Error;

use crate::provenance_wire::RunnerExit;
use crate::report_opening::{ReportOpening, open_report};
use crate::report_queries::{report_incomplete_cases, report_run_result};
use crate::report_shell::{ShellRenderRefusal, render_report_html};
use crate::report_text::verdict_text;
use crate::report_wire::RunReport;

#[derive(Clone, Copy)]
pub(crate) struct ReportOutputPaths<'path> {
    pub(crate) json: &'path Utf8Path,
    pub(crate) html: &'path Utf8Path,
}

pub(crate) struct IncompleteCaseNotice {
    pub(crate) address: ScenarioCase<String>,
    pub(crate) summary: String,
}

pub(crate) enum RenderExit {
    Incomplete,
    Propagate { exit: RunnerExit },
}

pub(crate) struct RenderedReportOutcome {
    pub(crate) verdict: String,
    pub(crate) report_html: Utf8PathBuf,
    pub(crate) incomplete_cases: Vec<IncompleteCaseNotice>,
    pub(crate) opening: ReportOpening,
    pub(crate) exit: RenderExit,
}

#[derive(Debug, Error)]
pub(crate) enum RenderReportRefusal {
    #[error("Cannot write {path}: {source}")]
    WriteFile {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot encode {path}: {source}")]
    EncodeJson {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(transparent)]
    RenderHtml(#[from] ShellRenderRefusal),
}

pub(crate) fn write_and_open_report(
    report: &RunReport,
    paths: ReportOutputPaths<'_>,
) -> Result<RenderedReportOutcome, RenderReportRefusal> {
    let html = render_report_html(report)?;
    write_json_file(paths.json, report)?;
    fs::write(paths.html, html).map_err(|source| RenderReportRefusal::WriteFile {
        path: paths.html.to_owned(),
        source,
    })?;
    let verdict = verdict_text(report);
    let incomplete_cases: Vec<IncompleteCaseNotice> = report_incomplete_cases(report)
        .into_iter()
        .map(|(address, summary)| IncompleteCaseNotice {
            address,
            summary: summary.to_owned(),
        })
        .collect();
    let opening = open_report(report.settings.open, report_run_result(report), paths.html);
    let exit = decide_render_exit(report.run.exit, &incomplete_cases);
    Ok(RenderedReportOutcome {
        verdict,
        report_html: paths.html.to_owned(),
        incomplete_cases,
        opening,
        exit,
    })
}

pub(crate) fn runner_exit_code(exit: RunnerExit) -> ExitCode {
    match exit {
        RunnerExit::Code { code } => match u8::try_from(code) {
            Ok(byte) => ExitCode::from(byte),
            Err(_) => ExitCode::FAILURE,
        },
        RunnerExit::Signal { .. } => ExitCode::FAILURE,
    }
}

fn decide_render_exit(
    runner_exit: RunnerExit,
    incomplete_cases: &[IncompleteCaseNotice],
) -> RenderExit {
    match runner_exit {
        RunnerExit::Code { code: 0 } if !incomplete_cases.is_empty() => RenderExit::Incomplete,
        RunnerExit::Code { .. } | RunnerExit::Signal { .. } => {
            RenderExit::Propagate { exit: runner_exit }
        }
    }
}

fn write_json_file(path: &Utf8Path, report: &RunReport) -> Result<(), RenderReportRefusal> {
    let file = File::create(path).map_err(|source| RenderReportRefusal::WriteFile {
        path: path.to_owned(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, report).map_err(|source| {
        RenderReportRefusal::EncodeJson {
            path: path.to_owned(),
            source,
        }
    })?;
    writer
        .flush()
        .map_err(|source| RenderReportRefusal::WriteFile {
            path: path.to_owned(),
            source,
        })
}
