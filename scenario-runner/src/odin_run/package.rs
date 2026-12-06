//! The commands and artifacts for one Odin test package.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::process::{Command, Output};
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then_report::{BinaryEvidence, OdinTiming, RunnerExit, ScenarioFilters};

use super::catalog::{self, CatalogPresence};
use super::{NativeSelection, OdinInvocation, OdinRunRefusal, PackageCoverage};
use crate::run_directory::RunDirectory;
use crate::run_refusal::{CommandRefusal, RunRefusal, captured_output, command_line, runner_exit};

pub(super) struct OdinPackage {
    directory: Utf8PathBuf,
    executable: Utf8PathBuf,
    output_name: String,
    native_report: Utf8PathBuf,
    catalog: CatalogPresence,
    pub(super) evidence: Vec<BinaryEvidence>,
}

pub(super) fn prepare_all(
    invocation: &OdinInvocation,
    run: &RunDirectory,
    timing: &mut OdinTiming,
) -> Result<Vec<OdinPackage>, RunRefusal> {
    let mut packages = Vec::new();
    let mut cataloged = BTreeSet::new();
    for (index, directory) in invocation.packages.iter().enumerate() {
        // The first test binary with a package's catalog runs its cases.
        if matches!(invocation.coverage, PackageCoverage::Dependencies)
            && cataloged.contains(directory)
        {
            continue;
        }
        packages.push(prepare(
            index,
            directory,
            invocation,
            run,
            timing,
            &mut cataloged,
        )?);
    }
    Ok(packages)
}

fn prepare(
    index: usize,
    directory: &Utf8Path,
    invocation: &OdinInvocation,
    run: &RunDirectory,
    timing: &mut OdinTiming,
    cataloged: &mut BTreeSet<Utf8PathBuf>,
) -> Result<OdinPackage, RunRefusal> {
    let output_name = format!("odin-{index}");
    let executable = run
        .root
        .join(format!("{output_name}{}", std::env::consts::EXE_SUFFIX));
    let native_report = run.root.join(format!(".{output_name}-process.json"));
    let manifest = run.root.join(format!("{output_name}-dependencies.json"));
    let building = Instant::now();
    let mut command = Command::new("odin");
    command
        .arg("build")
        .arg(directory)
        .args(&invocation.build_flags)
        .arg("-build-mode:test")
        .arg(format!("-out:{executable}"))
        .arg(format!("-define:ODIN_TEST_JSON_REPORT={native_report}"));
    if matches!(invocation.coverage, PackageCoverage::Dependencies) {
        command
            .args(["-all-packages", "-export-dependencies:json"])
            .arg(format!("-export-dependencies-file:{manifest}"));
    }
    captured_output(&mut command)?;
    timing.build_elapsed += building.elapsed();
    timing.built_binaries += 1;

    let collecting = Instant::now();
    let collected = catalog::collect(
        invocation.coverage,
        directory,
        &manifest,
        &run.catalogs,
        &output_name,
        &invocation.selection,
        cataloged,
    )?;
    timing.collected_catalogs += collected.evidence.len();
    timing.catalog_elapsed += collecting.elapsed();
    Ok(OdinPackage {
        directory: directory.to_owned(),
        executable,
        output_name,
        native_report,
        catalog: collected.presence,
        evidence: collected.evidence,
    })
}

pub(super) fn execute(
    package: &OdinPackage,
    selection: &NativeSelection,
    filters: Option<&ScenarioFilters>,
    run: &RunDirectory,
) -> Result<RunnerExit, RunRefusal> {
    let mut command = package.command();
    command.env_remove("GIVEN_WHEN_THEN_CASE");
    match (&package.catalog, filters) {
        (CatalogPresence::Empty, None) => {
            command.env_remove("GIVEN_WHEN_THEN_RECORD_DIR");
            if let NativeSelection::Named(names) = selection {
                command.arg(format!(
                    "-tests:{}",
                    names
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            }
        }
        (CatalogPresence::DeclaredScenarios, _) | (CatalogPresence::Empty, Some(_)) => {
            let names = package
                .evidence
                .iter()
                .flat_map(BinaryEvidence::selected_test_names)
                .collect::<BTreeSet<_>>();
            if names.is_empty() {
                return Ok(RunnerExit::Code { code: 0 });
            }
            command
                .env("GIVEN_WHEN_THEN_RECORD_DIR", &run.attempts)
                .arg(format!(
                    "-tests:{}",
                    names.into_iter().collect::<Vec<_>>().join(",")
                ));
        }
    }
    let output = capture(package, &mut command, &run.root.join(&package.output_name))?;
    Ok(runner_exit(output.status))
}

impl OdinPackage {
    pub(super) fn command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command.current_dir(&self.directory);
        command
    }
}

pub(super) fn capture(
    package: &OdinPackage,
    command: &mut Command,
    artifact: &Utf8Path,
) -> Result<Output, RunRefusal> {
    let output = command.output().map_err(|source| CommandRefusal::Spawn {
        command: command_line(command),
        source,
    })?;
    write_artifact(
        Utf8Path::new(&format!("{artifact}-stdout.log")),
        &output.stdout,
    )?;
    write_artifact(
        Utf8Path::new(&format!("{artifact}-stderr.log")),
        &output.stderr,
    )?;
    let native = Utf8PathBuf::from(format!("{artifact}-native.json"));
    match fs::rename(&package.native_report, &native) {
        Ok(()) => {}
        // A process that stopped before producing its native report still has its logs and exit.
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(source) => {
            return Err(OdinRunRefusal::Artifact {
                path: native,
                source,
            }
            .into());
        }
    }
    Ok(output)
}

pub(super) fn write_artifact(path: &Utf8Path, content: &[u8]) -> Result<(), OdinRunRefusal> {
    fs::write(path, content).map_err(|source| OdinRunRefusal::Artifact {
        path: path.to_owned(),
        source,
    })
}
