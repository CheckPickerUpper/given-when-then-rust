//! Compare two saved reports without starting a test runner.

use std::fs::File;
use std::io::{self, BufWriter, Write};

use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use given_when_then_report::{
    ComparisonSide, ComparisonWriteRefusal, DuplicateComparisonCase, HtmlReportRefusal,
    ReportReadRefusal, compare_run_reports, read_run_report, render_comparison_html,
    write_run_comparison_json,
};
use jiff::Timestamp;
use thiserror::Error;

use crate::run_directory::temporary_report_directory;
use crate::run_refusal::RunRefusal;

#[derive(Args)]
pub(crate) struct CompareArguments {
    /// The previous run's saved report.json.
    #[arg(long)]
    previous: Utf8PathBuf,
    /// The current run's saved report.json.
    #[arg(long)]
    current: Utf8PathBuf,
    /// Where to put the new comparison directory [default: beside the current run].
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
}

/// The two files in a completed comparison directory.
pub(crate) struct ComparisonFiles {
    pub(crate) html: Utf8PathBuf,
    pub(crate) json: Utf8PathBuf,
}

/// The step and evidence for a comparison that could not be saved.
#[derive(Debug, Error)]
pub(crate) enum CompareRefusal {
    #[error("Cannot use the {side} input: {source}")]
    Read {
        side: ComparisonSide,
        #[source]
        source: ReportReadRefusal,
    },
    #[error("{path}: {source}")]
    Duplicate {
        path: Utf8PathBuf,
        #[source]
        source: DuplicateComparisonCase,
    },
    #[error(transparent)]
    Directory(#[from] Box<RunRefusal>),
    #[error("The comparison directory {path:?} has a name that is not UTF-8")]
    DirectoryName { path: std::path::PathBuf },
    #[error(transparent)]
    Render(#[from] HtmlReportRefusal),
    #[error("Cannot write {path}: {source}")]
    Write {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot write {path}: {source}")]
    WriteJson {
        path: Utf8PathBuf,
        #[source]
        source: ComparisonWriteRefusal,
    },
}

/// Loads two saved runs and publishes their comparison files together.
pub(crate) fn compare_saved_runs(
    arguments: &CompareArguments,
) -> Result<ComparisonFiles, CompareRefusal> {
    let previous = read_run_report(&arguments.previous).map_err(|source| CompareRefusal::Read {
        side: ComparisonSide::Previous,
        source,
    })?;
    let current = read_run_report(&arguments.current).map_err(|source| CompareRefusal::Read {
        side: ComparisonSide::Current,
        source,
    })?;
    let comparison = compare_run_reports(&previous, &current).map_err(|source| {
        let path = match source.side {
            ComparisonSide::Previous => &arguments.previous,
            ComparisonSide::Current => &arguments.current,
        };
        CompareRefusal::Duplicate {
            path: path.clone(),
            source,
        }
    })?;

    let html = render_comparison_html(&comparison)?;
    let parent = arguments
        .report_dir
        .as_deref()
        .unwrap_or_else(|| beside_run(&arguments.current, &current.run.id));
    let parent = camino::absolute_utf8(parent).map_err(|source| {
        Box::new(RunRefusal::CreateDirectory {
            directory: parent.to_owned(),
            source,
        })
    })?;
    let directory =
        temporary_report_directory(&parent, "compare", Timestamp::now()).map_err(Box::new)?;
    let root =
        Utf8Path::from_path(directory.path()).ok_or_else(|| CompareRefusal::DirectoryName {
            path: directory.path().to_owned(),
        })?;

    let html_path = root.join("report.html");
    write_comparison_file(&html_path, |file| {
        file.write_all(html.as_bytes())
            .map_err(|source| CompareRefusal::Write {
                path: html_path.clone(),
                source,
            })
    })?;
    let json_path = root.join("comparison.json");
    write_comparison_file(&json_path, |file| {
        write_run_comparison_json(&comparison, file).map_err(|source| CompareRefusal::WriteJson {
            path: json_path.clone(),
            source,
        })
    })?;
    drop(directory.keep());
    Ok(ComparisonFiles {
        html: html_path,
        json: json_path,
    })
}

fn beside_run<'path>(report: &'path Utf8Path, id: &str) -> &'path Utf8Path {
    let Some(parent) = report.parent() else {
        return Utf8Path::new(".");
    };
    if parent.file_name() == Some(id) {
        return parent
            .parent()
            .filter(|path| !path.as_str().is_empty())
            .unwrap_or(Utf8Path::new("."));
    }
    if parent.as_str().is_empty() {
        return Utf8Path::new(".");
    }
    parent
}

fn write_comparison_file(
    path: &Utf8Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), CompareRefusal>,
) -> Result<(), CompareRefusal> {
    let refusal = |source| CompareRefusal::Write {
        path: path.to_owned(),
        source,
    };
    let mut file = BufWriter::new(File::create_new(path).map_err(refusal)?);
    write(&mut file)?;
    file.flush().map_err(refusal)
}
