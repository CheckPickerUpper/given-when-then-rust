use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::ExitCode;
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use cargo_metadata::MetadataCommand;
use jiff::Timestamp;

use crate::build_run_input::{BuildRunInputRequest, build_run_input};
use crate::catalog_tests::record_catalogs;
use crate::report_tool::{ReportTool, read_project_settings, render_run};
use crate::run_directory::RunDirectory;
use crate::run_input_wire::{RunDetail, RunInput, RunProvenance, RunTiming};
use crate::run_provenance::run_with_provenance;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{CargoTool, RunnerDiscovery, RunnerInvocation};
use crate::rust_metadata::{RustRunMetadata, RustRunnerKind};
use crate::step_conversion::duration_milliseconds;
use crate::workspace_manifest::record_manifest;

#[derive(Clone, Copy)]
pub(crate) struct RuntimeTools<'tool> {
    pub(crate) cargo: &'tool CargoTool,
    pub(crate) report: &'tool ReportTool,
}

pub(crate) fn run_and_report(
    tools: RuntimeTools<'_>,
    invocation: &RunnerInvocation,
    report_directory: Option<Utf8PathBuf>,
) -> Result<ExitCode, RunRefusal> {
    let started_at = Timestamp::now();
    let manifest_options = invocation.manifest_options()?;
    let mut command = MetadataCommand::new();
    command.cargo_path(tools.cargo.executable());
    if let Some(options) = &manifest_options {
        command.manifest_path(options.path.as_std_path());
    }
    let metadata = command.no_deps().exec().map_err(RunRefusal::Metadata)?;
    let manifest = record_manifest(manifest_options.as_ref(), &metadata.workspace_root)?;
    let settings = read_project_settings(tools.report, &metadata.workspace_root)?;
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
    } = commands.discover(tools.cargo, &metadata, &run)?;
    let listing_elapsed = listing_started.elapsed();
    let listed_binaries = binaries.len();
    eprintln!("Listed {listed_binaries} test binaries in {listing_elapsed:.3?}");

    let catalog_started = Instant::now();
    let mut binaries = record_catalogs(binaries, &run.catalogs)?;
    let catalog_elapsed = catalog_started.elapsed();
    let collected_catalogs: usize = binaries
        .iter()
        .map(|binary| binary.evidence.catalog_count())
        .sum();
    eprintln!("Collected {collected_catalogs} catalogs in {catalog_elapsed:.3?}");

    let execution = commands.into_execution(
        tools.cargo,
        &metadata,
        &run,
        &mut binaries,
        &eligible_cargo_tests,
    )?;
    let observed = run_with_provenance(execution, &metadata.workspace_root, binaries)?;

    let (evidence, artifacts): (Vec<_>, Vec<_>) = observed
        .binaries
        .into_iter()
        .map(|binary| (binary.evidence, binary.digest))
        .unzip();
    let runner_kind = RustRunnerKind::from(invocation.cargo_runner());
    let runner_metadata = RustRunMetadata {
        runner_kind,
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
    let run_input = build_run_input(BuildRunInputRequest {
        id: run.id.clone(),
        started_at,
        finished_at: Timestamp::now(),
        workspace: metadata.workspace_root,
        runner_kind,
        runner_arguments: observed.arguments,
        runner_metadata,
        settings,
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
    write_run_input_file(&run.run_input, &run_input)?;
    Ok(render_run(tools.report, &run.root)?)
}

fn write_run_input_file(path: &Utf8Path, run_input: &RunInput) -> Result<(), RunRefusal> {
    let file = File::create(path).map_err(|source| RunRefusal::RunInputFile {
        path: path.to_owned(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, run_input).map_err(|source| {
        RunRefusal::WriteRunInput {
            path: path.to_owned(),
            source,
        }
    })?;
    writer.flush().map_err(|source| RunRefusal::RunInputFile {
        path: path.to_owned(),
        source,
    })
}
