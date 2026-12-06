//! Build Odin test packages and join their catalog and attempt files.

mod catalog;
mod package;
mod retries;

use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use given_when_then_report::{
    DiscoveryEvidence, ManifestReplay, OdinTiming, RunFacts, RunIdentity, RunScope, RunnerExit,
    ScenarioFilters, SourceProvenance, TestRunner, compare_run_readings, join_run_report,
    select_scenario_tests,
};
use jiff::Timestamp;
use thiserror::Error;

use crate::report_run::{RunOutcome, run_exit, write_run_outcome};
use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;
use crate::settings_file::read_run_settings;
use crate::source_revision::read_checkout;

#[derive(Args)]
pub(crate) struct OdinArguments {
    /// Where to write run directories [default: <repository>/target/given-when-then].
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
    /// Require this scenario tag. Repeat to require more tags.
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// Require this exact behavior ID.
    #[arg(long = "behavior")]
    behaviors: Vec<String>,
    /// Require this exact Feature name.
    #[arg(long = "feature")]
    features: Vec<String>,
    /// Package directories followed by Odin build flags or -tests:<names>.
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    arguments: Vec<String>,
}

#[derive(Debug, Error)]
pub(crate) enum OdinRunRefusal {
    #[error("Supply an Odin package directory before the Odin flags")]
    NoPackage,
    #[error("Cannot resolve Odin package {path}: {source}")]
    Package {
        path: Utf8PathBuf,
        source: io::Error,
    },
    #[error("Odin package {path} was supplied twice")]
    DuplicatePackage { path: Utf8PathBuf },
    #[error("Cannot locate the repository for Odin package {package} at {candidate}: {source}")]
    Repository {
        package: Utf8PathBuf,
        candidate: Utf8PathBuf,
        source: io::Error,
    },
    #[error("Cannot access Odin artifact {path}: {source}")]
    Artifact {
        path: Utf8PathBuf,
        source: io::Error,
    },
    #[error("Cannot decode the Odin catalog for {package} from {path}: {source}")]
    Catalog {
        package: Utf8PathBuf,
        path: Utf8PathBuf,
        source: serde_json::Error,
    },
    #[error(
        "Odin test selection {flag:?} must name at least one test, without empty comma-separated names"
    )]
    EmptyTestName { flag: String },
    #[error(
        "{flag:?} would replace the test binary, selection or native report created by this command"
    )]
    OwnedBuildFlag { flag: String },
    #[error("Cannot decode the Odin catalog bundle from {manifest}: {source}")]
    DependencyCatalog {
        manifest: Utf8PathBuf,
        source: serde_json::Error,
    },
    #[error("Cannot encode the Odin catalog at {path}: {source}")]
    EncodeCatalog {
        path: Utf8PathBuf,
        source: serde_json::Error,
    },
}

enum NativeSelection {
    All,
    Named(BTreeSet<String>),
}

impl NativeSelection {
    fn from_names(names: BTreeSet<String>) -> Self {
        if names.is_empty() {
            return Self::All;
        }
        Self::Named(names)
    }

    fn includes(&self, test: &str) -> bool {
        match self {
            Self::All => true,
            Self::Named(names) => {
                names.contains(test)
                    || test
                        .rsplit_once('.')
                        .is_some_and(|(_, name)| names.contains(name))
            }
        }
    }
}

struct OdinInvocation {
    packages: Vec<Utf8PathBuf>,
    build_flags: Vec<String>,
    selection: NativeSelection,
    coverage: PackageCoverage,
}

#[derive(Clone, Copy)]
enum PackageCoverage {
    Root,
    Dependencies,
}

pub(crate) fn run_odin(arguments: OdinArguments) -> Result<RunOutcome, RunRefusal> {
    let filters = ScenarioFilters::parse(arguments.tags, arguments.behaviors, arguments.features)?;
    let invocation = read_invocation(&arguments.arguments)?;
    let first = invocation
        .packages
        .first()
        .ok_or(OdinRunRefusal::NoPackage)?;
    let workspace = repository_root(first)?;
    let settings = read_run_settings(&workspace)?;
    let report_directory = match arguments.report_dir {
        Some(path) => {
            let absolute =
                std::path::absolute(&path).map_err(|source| OdinRunRefusal::Artifact {
                    path: path.clone(),
                    source,
                })?;
            Utf8PathBuf::from_path_buf(absolute)
                .map_err(|path| RunRefusal::RunDirectoryName { path })?
        }
        None => workspace.join("target/given-when-then"),
    };
    let started_at = Timestamp::now();
    let run = RunDirectory::create(&report_directory, started_at)?;
    let before = read_checkout(&workspace);
    let mut timing = OdinTiming {
        built_binaries: 0,
        collected_catalogs: 0,
        build_elapsed: Duration::ZERO,
        catalog_elapsed: Duration::ZERO,
        test_elapsed: Duration::ZERO,
    };
    let mut packages = package::prepare_all(&invocation, &run, &mut timing)?;
    if let Some(filters) = &filters {
        select_scenario_tests(
            filters,
            packages
                .iter_mut()
                .flat_map(|package| &mut package.evidence),
        )?;
    }
    let testing = Instant::now();
    let mut exit = RunnerExit::Code { code: 0 };
    for package in &packages {
        let observed = package::execute(package, &invocation.selection, filters.as_ref(), &run)?;
        if matches!(exit, RunnerExit::Code { code: 0 }) {
            exit = observed;
        }
    }
    let outputs = retries::retry_failures(&packages, &run, settings.retries)?;
    timing.test_elapsed = testing.elapsed();
    let scope = match filters {
        Some(filters) => RunScope::Filtered {
            filters,
            cargo_targets: None,
        },
        None => RunScope::Original,
    };
    let after = read_checkout(&workspace);
    let facts = RunFacts {
        id: run.id,
        started_at,
        finished_at: Timestamp::now(),
        runner: TestRunner::Odin,
        arguments: arguments.arguments,
        identity: RunIdentity::Recorded {
            workspace: workspace.to_string(),
            scope,
            manifest: ManifestReplay::NotRecorded,
        },
        discovery: DiscoveryEvidence::Odin(timing),
        source: SourceProvenance {
            commit: compare_run_readings(before.commit, after.commit),
            worktree: compare_run_readings(before.worktree, after.worktree),
        },
        binaries: Vec::new(),
        exit,
    };
    let report = join_run_report(
        facts,
        settings.report,
        packages.into_iter().flat_map(|package| package.evidence),
        &run.attempts,
        &workspace,
        outputs,
    )?;
    write_run_outcome(&report, &run.root, settings.open, run_exit(&report))
}

fn repository_root(package: &Utf8Path) -> Result<Utf8PathBuf, OdinRunRefusal> {
    for ancestor in package.ancestors() {
        let candidate = ancestor.join(".git");
        if candidate
            .try_exists()
            .map_err(|source| OdinRunRefusal::Repository {
                package: package.to_owned(),
                candidate,
                source,
            })?
        {
            return Ok(ancestor.to_owned());
        }
    }
    Ok(package.to_owned())
}

fn read_invocation(arguments: &[String]) -> Result<OdinInvocation, OdinRunRefusal> {
    let split = arguments
        .iter()
        .position(|argument| argument.starts_with('-'))
        .unwrap_or(arguments.len());
    let (package_names, flags) = arguments.split_at(split);
    if package_names.is_empty() {
        return Err(OdinRunRefusal::NoPackage);
    }
    let mut declared = BTreeSet::new();
    let mut packages = Vec::new();
    for name in package_names {
        let path =
            Utf8Path::new(name)
                .canonicalize_utf8()
                .map_err(|source| OdinRunRefusal::Package {
                    path: Utf8PathBuf::from(name),
                    source,
                })?;
        if !declared.insert(path.clone()) {
            return Err(OdinRunRefusal::DuplicatePackage { path });
        }
        packages.push(path);
    }
    let mut selected = BTreeSet::new();
    let mut build_flags = Vec::new();
    let mut coverage = PackageCoverage::Root;
    for flag in flags {
        if let Some(names) = flag.strip_prefix("-tests:") {
            for name in names.split(',') {
                if name.is_empty() {
                    return Err(OdinRunRefusal::EmptyTestName { flag: flag.clone() });
                }
                selected.insert(name.to_owned());
            }
            continue;
        }
        if flag == "-all-packages" {
            coverage = PackageCoverage::Dependencies;
            continue;
        }
        if [
            "-out:",
            "-build-mode:",
            "-define:ODIN_TEST_JSON_REPORT=",
            "-define:ODIN_TEST_NAMES=",
        ]
        .iter()
        .any(|prefix| flag.starts_with(prefix))
        {
            return Err(OdinRunRefusal::OwnedBuildFlag { flag: flag.clone() });
        }
        build_flags.push(flag.clone());
    }
    if matches!(coverage, PackageCoverage::Dependencies)
        && let Some(flag) = build_flags.iter().find(|flag| {
            flag.starts_with("-export-dependencies:")
                || flag.starts_with("-export-dependencies-file:")
        })
    {
        return Err(OdinRunRefusal::OwnedBuildFlag { flag: flag.clone() });
    }
    Ok(OdinInvocation {
        packages,
        build_flags,
        selection: NativeSelection::from_names(selected),
        coverage,
    })
}
