//! One run: list the tests, save the catalogs, run the tests once, and write the report.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::{Metadata, MetadataCommand};
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_report::{
    DiscoveryEvidence, DiscoveryTiming, GoRetryHistory, HtmlReportPaths, LocatedCaseKind, RunFacts,
    RunIdentity, RunReport, RunnerExit, SelectedResults, join_run_report, read_go_run_directory,
    read_luau_run_directory, verdict_text, write_attempt_record_json, write_html_report,
    write_run_report_json,
};
use jiff::Timestamp;

use crate::catalog_tests::record_catalogs;
use crate::report_opening::{ReportOpening, open_report};
use crate::run_directory::RunDirectory;
use crate::run_provenance::run_with_provenance;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{RunnerDiscovery, RunnerInvocation, invocation_scope};
use crate::settings_file::{OpenReport, read_run_settings};
use crate::workspace_manifest::record_manifest;

/// What a finished run tells the user and how the command exits.
pub(crate) struct RunOutcome {
    pub(crate) verdict: String,
    pub(crate) html_report: Utf8PathBuf,
    pub(crate) opening: ReportOpening,
    pub(crate) exit: RunExit,
}

/// How the report command exits after it has saved the run's evidence.
pub(crate) enum RunExit {
    Reported,
    /// The runner's own exit, with the selected cases that left no readable result, which the
    /// command names; a runner that failed keeps its code.
    Native {
        exit: RunnerExit,
        unread: Vec<ScenarioCase<String>>,
    },
    /// The runner succeeded, but a selected case left no readable result.
    Incomplete {
        first: ScenarioCase<String>,
        remaining: Vec<ScenarioCase<String>>,
    },
}

/// Runs the tests once, writes `report.json` and `report.html` in a new run directory, and opens
/// the page when the settings ask for it.
pub(crate) fn run_and_report(
    invocation: &RunnerInvocation,
    report_directory: Option<Utf8PathBuf>,
) -> Result<RunOutcome, RunRefusal> {
    let started_at = Timestamp::now();
    let manifest_options = invocation.manifest_options()?;
    let mut command = MetadataCommand::new();
    if let Some(options) = &manifest_options {
        command.manifest_path(options.path.as_std_path());
    }
    let metadata = command.no_deps().exec().map_err(RunRefusal::Metadata)?;
    let manifest = record_manifest(manifest_options.as_ref(), &metadata.workspace_root)?;
    let settings = read_run_settings(&metadata.workspace_root)?;
    let report_directory = match report_directory {
        Some(directory) => camino::absolute_utf8(&directory)
            .map_err(|source| RunRefusal::CreateDirectory { directory, source })?,
        None => metadata.target_directory.join("given-when-then"),
    };
    let run = RunDirectory::create(&report_directory, started_at)?;

    invocation.prepare(&run)?;
    let commands = invocation.commands(&run)?;
    let listing_started = Instant::now();
    let RunnerDiscovery {
        binaries,
        eligible_cargo_tests,
    } = commands.discover(&metadata, &run)?;
    let listing_elapsed = listing_started.elapsed();
    let listed_binaries = binaries.len();
    eprintln!("Listed {listed_binaries} test binaries in {listing_elapsed:.3?}");

    let catalog_started = Instant::now();
    let mut binaries = record_catalogs(binaries, &run.catalogs)?;
    let catalog_elapsed = catalog_started.elapsed();
    let collected_catalogs = binaries
        .iter()
        .map(|binary| binary.evidence.catalog_count())
        .sum();
    eprintln!("Collected {collected_catalogs} catalogs in {catalog_elapsed:.3?}");
    let discovery = DiscoveryEvidence::Recorded(DiscoveryTiming {
        listed_binaries,
        listing_elapsed,
        collected_catalogs,
        catalog_elapsed,
    });

    let execution =
        commands.into_execution(&metadata, &run, &mut binaries, &eligible_cargo_tests)?;
    let observed = run_with_provenance(execution, &metadata.workspace_root, binaries)?;

    let (evidence, digests): (Vec<_>, Vec<_>) = observed
        .binaries
        .into_iter()
        .map(|binary| (binary.evidence, binary.digest))
        .unzip();
    let facts = RunFacts {
        id: run.id.clone(),
        started_at,
        finished_at: Timestamp::now(),
        runner: invocation.test_runner(),
        arguments: observed.arguments,
        identity: RunIdentity::Recorded {
            workspace: workspace_name(&metadata).to_owned(),
            scope: invocation_scope(invocation, observed.cargo_targets),
            manifest,
        },
        discovery,
        source: observed.source,
        binaries: digests,
        exit: observed.exit,
    };
    let report = join_run_report(
        facts,
        settings.report,
        evidence,
        &run.attempts,
        &metadata.workspace_root,
        invocation.outputs(&run),
    )?;
    write_run_outcome(&report, &run.root, settings.open, run_exit(&report))
}

/// Writes the report of a run `gwt test` saved and opens it according to the workspace's settings.
pub(crate) fn report_go_run(
    run_directory: &Utf8Path,
    retry_history: GoRetryHistory,
) -> Result<RunOutcome, RunRefusal> {
    let run = read_go_run_directory(run_directory).map_err(Box::new)?;
    let settings = read_run_settings(run.workspace())?;
    let report = run
        .report_with_retry_history(settings.report, retry_history)
        .map_err(Box::new)?;
    write_run_outcome(&report, run_directory, settings.open, RunExit::Reported)
}

/// Writes the report of a run `oja-gwt test` saved, with the settings of the project it tested,
/// and opens the page when those settings ask for it.
pub(crate) fn report_luau_run(run_directory: &Utf8Path) -> Result<RunOutcome, RunRefusal> {
    let run = read_luau_run_directory(run_directory).map_err(Box::new)?;
    let settings = read_run_settings(run.workspace())?;
    let report = run.report(settings.report).map_err(Box::new)?;
    write_attempt_files(&report, run_directory)?;
    write_run_outcome(&report, run_directory, settings.open, run_exit(&report))
}

/// Writes each attempt the report joined from Lune's output to `attempts/`, under the name the
/// report gives it, in the record format a Rust test writes there.
fn write_attempt_files(report: &RunReport, run: &Utf8Path) -> Result<(), RunRefusal> {
    let directory = run.join("attempts");
    std::fs::create_dir_all(&directory).map_err(|source| RunRefusal::CreateDirectory {
        directory: directory.clone(),
        source,
    })?;
    for located in report.located_cases() {
        let case = match located.case {
            LocatedCaseKind::Written { case, .. } => case,
            LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => continue,
        };
        for attempt in case.report_case().outcome.saved_attempts() {
            let path = directory.join(&attempt.file);
            write_report_file(&path, |file| {
                write_attempt_record_json(attempt, file).map_err(|source| RunRefusal::WriteJson {
                    path: path.clone(),
                    source,
                })
            })?;
        }
    }
    Ok(())
}

pub(crate) fn write_run_outcome(
    report: &RunReport,
    directory: &Utf8Path,
    open: OpenReport,
    exit: RunExit,
) -> Result<RunOutcome, RunRefusal> {
    let html_report = write_report_files(report, directory)?;
    Ok(RunOutcome {
        verdict: verdict_text(report),
        opening: open_report(open, report.run_result(), &html_report),
        html_report,
        exit,
    })
}

fn workspace_name(metadata: &Metadata) -> &str {
    match metadata.root_package() {
        Some(package) => package.name.as_str(),
        None => metadata
            .workspace_root
            .file_name()
            .unwrap_or(metadata.workspace_root.as_str()),
    }
}

pub(crate) fn run_exit(report: &RunReport) -> RunExit {
    let unread = match report.check_selected_results() {
        SelectedResults::Complete => Vec::new(),
        SelectedResults::Incomplete { first, remaining } => {
            match report.run.exit {
                RunnerExit::Code { code: 0 } => {
                    return RunExit::Incomplete {
                        first: ScenarioCase::from(first),
                        remaining: remaining.into_iter().map(ScenarioCase::from).collect(),
                    };
                }
                RunnerExit::Code { .. } | RunnerExit::Signal { .. } => {}
            }
            std::iter::once(first)
                .chain(remaining)
                .map(ScenarioCase::from)
                .collect()
        }
    };
    RunExit::Native {
        exit: report.run.exit.clone(),
        unread,
    }
}

fn write_report_files(report: &RunReport, run: &Utf8Path) -> Result<Utf8PathBuf, RunRefusal> {
    let json_path = run.join("report.json");
    write_report_file(&json_path, |file| {
        write_run_report_json(report, file).map_err(|source| RunRefusal::WriteJson {
            path: json_path.clone(),
            source,
        })
    })?;
    let html_path = run.join("report.html");
    write_html_report(
        report,
        HtmlReportPaths {
            html: &html_path,
            report_json: &json_path,
        },
    )
    .map_err(|source| RunRefusal::WriteHtml {
        path: html_path.clone(),
        source,
    })?;
    Ok(html_path)
}

/// Creates the file, writes it through a buffer, and flushes it so a failed write is seen.
fn write_report_file(
    path: &Utf8Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), RunRefusal>,
) -> Result<(), RunRefusal> {
    let file_failure = |source| RunRefusal::ReportFile {
        path: path.to_owned(),
        source,
    };
    let mut file = BufWriter::new(File::create(path).map_err(file_failure)?);
    write(&mut file)?;
    file.flush().map_err(file_failure)
}
