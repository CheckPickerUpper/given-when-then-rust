use std::process::ExitCode;
use std::time::Instant;

use camino::Utf8PathBuf;
use cargo_metadata::MetadataCommand;
use jiff::Timestamp;

use crate::build_report::{BuildReportRequest, build_run_report};
use crate::catalog_tests::record_catalogs;
use crate::provenance_wire::RunProvenance;
use crate::report_opening::ReportOpening;
use crate::report_render::{
    RenderExit, RenderedReportOutcome, ReportOutputPaths, runner_exit_code, write_and_open_report,
};
use crate::report_wire::{RunDetail, RunTiming};
use crate::run_directory::{CreateDirectoryRefusal, create_run_directory};
use crate::run_provenance::run_with_provenance;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{CargoTool, RunnerDiscovery, RunnerInvocation};
use crate::rust_metadata::RustRunMetadata;
use crate::settings_file::read_project_settings;
use crate::step_conversion::duration_milliseconds;
use crate::workspace_manifest::record_manifest;

pub(crate) fn run_and_report(
    cargo: &CargoTool,
    invocation: &RunnerInvocation,
    report_directory: Option<Utf8PathBuf>,
) -> Result<ExitCode, RunRefusal> {
    let started_at = Timestamp::now();
    let manifest_options = invocation.manifest_options()?;
    let mut command = MetadataCommand::new();
    command.cargo_path(cargo.executable());
    if let Some(options) = &manifest_options {
        command.manifest_path(options.path.as_std_path());
    }
    let metadata = command.no_deps().exec().map_err(RunRefusal::Metadata)?;
    let manifest = record_manifest(manifest_options.as_ref(), &metadata.workspace_root)?;
    let settings = read_project_settings(&metadata.workspace_root)?;
    let report_directory = match report_directory {
        Some(directory) => camino::absolute_utf8(&directory)
            .map_err(|source| CreateDirectoryRefusal { directory, source })?,
        None => metadata.target_directory.join("given-when-then"),
    };
    let run = create_run_directory(&report_directory, started_at)?;

    invocation.prepare(&run)?;
    let commands = invocation.commands(&run)?;
    let listing_started = Instant::now();
    let RunnerDiscovery {
        binaries,
        eligible_cargo_tests,
    } = commands.discover(cargo, &metadata, &run)?;
    let listing_elapsed = listing_started.elapsed();
    let listed_binaries = binaries.len();
    eprintln!("Listed {listed_binaries} test binaries in {listing_elapsed:.3?}");

    let catalog_started = Instant::now();
    let mut binaries = record_catalogs(binaries, &run.catalogs)?;
    let catalog_elapsed = catalog_started.elapsed();
    let collected_catalogs: usize = binaries
        .iter()
        .map(|binary| binary.evidence.catalogs.len())
        .sum();
    eprintln!("Collected {collected_catalogs} catalogs in {catalog_elapsed:.3?}");

    let execution =
        commands.into_execution(cargo, &metadata, &run, &mut binaries, &eligible_cargo_tests)?;
    let observed = run_with_provenance(execution, &metadata.workspace_root, binaries)?;

    let (evidence, artifacts): (Vec<_>, Vec<_>) = observed
        .binaries
        .into_iter()
        .map(|binary| (binary.evidence, binary.digest))
        .unzip();
    let runner_metadata = RustRunMetadata {
        runner_kind: invocation.cargo_runner(),
        manifest,
        cargo_targets: observed.cargo_targets,
    };
    let timings = vec![
        RunTiming {
            label: "Test listing".to_owned(),
            duration_ms: duration_milliseconds(listing_elapsed),
        },
        RunTiming {
            label: "Catalog collection".to_owned(),
            duration_ms: duration_milliseconds(catalog_elapsed),
        },
    ];
    let details = vec![
        RunDetail {
            label: "Listed test binaries".to_owned(),
            value: listed_binaries.to_string(),
        },
        RunDetail {
            label: "Collected catalogs".to_owned(),
            value: collected_catalogs.to_string(),
        },
    ];
    let report = build_run_report(BuildReportRequest {
        id: run.id.clone(),
        started_at,
        finished_at: Timestamp::now(),
        workspace: metadata.workspace_root,
        report_json: run.report_json.clone(),
        runner_arguments: observed.arguments,
        runner_metadata,
        settings: settings.report,
        exit: observed.exit,
        provenance: RunProvenance {
            source: observed.source,
            artifacts,
        },
        filters: invocation.applied_filters(),
        timings,
        details,
        binaries: evidence,
        attempts_directory: run.attempts.clone(),
        outputs: invocation.outputs(&run),
    })?;
    let outcome = write_and_open_report(
        &report,
        ReportOutputPaths {
            json: &run.report_json,
            html: &run.report_html,
        },
    )?;
    Ok(present_rendered_report(&outcome))
}

fn present_rendered_report(outcome: &RenderedReportOutcome) -> ExitCode {
    println!("{}", outcome.verdict);
    println!("{}", outcome.report_html);
    match &outcome.opening {
        ReportOpening::Failed { path, source } => {
            eprintln!("cargo given-when-then: Cannot open {path}: {source}");
        }
        ReportOpening::NotAsked | ReportOpening::Opened => {}
    }
    for notice in &outcome.incomplete_cases {
        eprintln!("Incomplete: {}: {}", notice.address, notice.summary);
    }
    match outcome.exit {
        RenderExit::Incomplete => ExitCode::from(3),
        RenderExit::Propagate { exit } => runner_exit_code(exit),
    }
}
