//! Execute Gleam's native tests and join their written cases in the shared report.

mod execute;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use given_when_then::panic_location::SourcePosition;
use given_when_then::scenario_catalog::{
    CatalogFragment, CatalogScenario, Feature, FeatureSection, MatcherRegistration, ScenarioBody,
    ScenarioCases, ScenarioCatalog, ScenarioRun, SkippedCases,
};
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_report::{
    BinaryEvidence, DiscoveryEvidence, Exclusion, ManifestReplay, RerunTarget, RunFacts,
    RunIdentity, RunScope, ScenarioFilters, SourceProvenance, TestRunner, TestSelection,
    compare_run_readings, join_run_report, select_scenario_tests,
};
use jiff::Timestamp;
use serde::Deserialize;
use thiserror::Error;

use crate::report_run::{RunOutcome, run_exit, write_run_outcome};
use crate::run_directory::RunDirectory;
use crate::run_refusal::{RunRefusal, captured_output};
use crate::settings_file::read_run_settings;
use crate::source_revision::read_checkout;

#[derive(Args)]
pub(crate) struct GleamArguments {
    /// Gleam project directories to run together.
    #[arg(required = true)]
    projects: Vec<Utf8PathBuf>,
    /// Where to write the run directory [default: <project>/build/given-when-then].
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
    /// Require this scenario tag. Repeat to require several tags.
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// Require this exact behavior ID.
    #[arg(long = "behavior")]
    behaviors: Vec<String>,
    /// Require this exact Feature name.
    #[arg(long = "feature")]
    features: Vec<String>,
}

#[derive(Debug, Error)]
pub(crate) enum GleamRunRefusal {
    #[error("Cannot resolve Gleam project {path}: {source}")]
    Project {
        path: Utf8PathBuf,
        source: io::Error,
    },
    #[error("Cannot decode the Gleam catalog from {project}: {source}")]
    Catalog {
        project: Utf8PathBuf,
        source: serde_json::Error,
    },
    #[error("Cannot access Gleam run artifact {path}: {source}")]
    Artifact {
        path: Utf8PathBuf,
        source: io::Error,
    },
    #[error("No Gleam project was supplied")]
    NoProjects,
    #[error("Gleam project {project} is listed twice")]
    DuplicateProject { project: Utf8PathBuf },
    #[error("Behavior {behavior:?} was declared in both {first} and {second}")]
    DuplicateBehavior {
        behavior: String,
        first: SourcePosition,
        second: SourcePosition,
    },
    #[error("Gleam project {project} no longer declares the saved case {case} as {native_test}")]
    UnknownCase {
        project: Utf8PathBuf,
        case: ScenarioCase<String>,
        native_test: String,
    },
}

enum Selection {
    All,
    Filters(ScenarioFilters),
    Exact(RerunTarget),
}

struct Project {
    directory: Utf8PathBuf,
    declarations: BTreeMap<String, SourcePosition>,
    cases: BTreeMap<String, String>,
    evidence: BinaryEvidence,
}

struct PlannedCases {
    cases: BTreeMap<String, String>,
    tests: TestSelection,
}

#[derive(Deserialize)]
struct CatalogWithLocations {
    features: Vec<Feature<LocatedScenario>>,
    #[serde(default)]
    matchers: Vec<MatcherRegistration>,
}

#[derive(Deserialize)]
struct LocatedScenario {
    #[serde(flatten)]
    scenario: CatalogScenario,
    position: SourcePosition,
}

impl CatalogWithLocations {
    fn split(self, directory: &Utf8Path) -> (ScenarioCatalog, BTreeMap<String, SourcePosition>) {
        let mut declarations = BTreeMap::new();
        let features = self
            .features
            .into_iter()
            .map(|feature| {
                let sections = feature
                    .sections
                    .into_iter()
                    .map(|section| {
                        let mapped =
                            section.try_map(|located| -> Result<_, std::convert::Infallible> {
                                let LocatedScenario {
                                    scenario,
                                    mut position,
                                } = located;
                                position.file = directory.join(position.file);
                                declarations.insert(scenario.behavior.clone(), position);
                                Ok(scenario)
                            });
                        match mapped {
                            Ok(section) => section,
                            Err(impossible) => match impossible {},
                        }
                    })
                    .collect();
                Feature {
                    name: feature.name,
                    sections,
                }
            })
            .collect();
        (
            ScenarioCatalog {
                features,
                matchers: self.matchers,
            },
            declarations,
        )
    }
}

struct ProjectRequest {
    projects: Vec<Utf8PathBuf>,
    report_dir: Option<Utf8PathBuf>,
    selection: Selection,
}

pub(crate) fn run_gleam(arguments: GleamArguments) -> Result<RunOutcome, RunRefusal> {
    let filters = ScenarioFilters::parse(arguments.tags, arguments.behaviors, arguments.features)?;
    let selection = match filters {
        Some(filters) => Selection::Filters(filters),
        None => Selection::All,
    };
    run_projects(ProjectRequest {
        projects: arguments.projects,
        report_dir: arguments.report_dir,
        selection,
    })
}

pub(crate) fn rerun_gleam_case(target: RerunTarget) -> Result<RunOutcome, RunRefusal> {
    run_projects(ProjectRequest {
        projects: vec![Utf8PathBuf::from(target.binary.as_str())],
        report_dir: None,
        selection: Selection::Exact(target),
    })
}

fn run_projects(request: ProjectRequest) -> Result<RunOutcome, RunRefusal> {
    let directories = project_directories(request.projects)?;
    let workspace = directories.first().ok_or(GleamRunRefusal::NoProjects)?;
    let settings = read_run_settings(workspace)?;
    let report_dir = match request.report_dir {
        Some(directory) => absolute_path(&directory)?,
        None => workspace.join("build/given-when-then"),
    };
    let started_at = Timestamp::now();
    let run = RunDirectory::create(&report_dir, started_at)?;
    let before = read_checkout(workspace);
    let mut projects = directories
        .iter()
        .enumerate()
        .map(|(index, directory)| discover_project(index, directory, &run, &request.selection))
        .collect::<Result<Vec<_>, _>>()?;
    unique_behaviors(&projects)?;
    if let Selection::Filters(filters) = &request.selection {
        select_scenario_tests(
            filters,
            projects.iter_mut().map(|project| &mut project.evidence),
        )?;
    }
    let execution = execute::test_projects(&projects, &request.selection, &run, settings.retries)?;
    let scope = match request.selection {
        Selection::All => RunScope::Original,
        Selection::Filters(filters) => RunScope::Filtered {
            filters,
            cargo_targets: None,
        },
        Selection::Exact(target) => RunScope::Rerun { target },
    };
    let after = read_checkout(workspace);
    let facts = RunFacts {
        id: run.id,
        started_at,
        finished_at: Timestamp::now(),
        runner: TestRunner::Gleam,
        arguments: directories.iter().map(ToString::to_string).collect(),
        identity: RunIdentity::Recorded {
            workspace: workspace.to_string(),
            scope,
            manifest: ManifestReplay::NotRecorded,
        },
        discovery: DiscoveryEvidence::NotRecorded,
        source: SourceProvenance {
            commit: compare_run_readings(before.commit, after.commit),
            worktree: compare_run_readings(before.worktree, after.worktree),
        },
        binaries: Vec::new(),
        exit: execution.exit,
    };
    let report = join_run_report(
        facts,
        settings.report,
        projects.into_iter().map(|project| project.evidence),
        &run.attempts,
        workspace,
        execution.outputs,
    )?;
    write_run_outcome(&report, &run.root, settings.open, run_exit(&report))
}

fn project_directories(projects: Vec<Utf8PathBuf>) -> Result<Vec<Utf8PathBuf>, GleamRunRefusal> {
    let mut declared = BTreeSet::new();
    projects
        .into_iter()
        .map(|path| {
            let project = path
                .canonicalize_utf8()
                .map_err(|source| GleamRunRefusal::Project { path, source })?;
            if !declared.insert(project.clone()) {
                return Err(GleamRunRefusal::DuplicateProject { project });
            }
            Ok(project)
        })
        .collect()
}

fn absolute_path(path: &Utf8Path) -> Result<Utf8PathBuf, GleamRunRefusal> {
    std::path::absolute(path)
        .and_then(|absolute| {
            Utf8PathBuf::from_path_buf(absolute).map_err(|path| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Not a UTF-8 path: {}", path.display()),
                )
            })
        })
        .map_err(|source| GleamRunRefusal::Artifact {
            path: path.to_owned(),
            source,
        })
}

fn discover_project(
    index: usize,
    directory: &Utf8Path,
    run: &RunDirectory,
    selection: &Selection,
) -> Result<Project, RunRefusal> {
    captured_output(
        Command::new("gleam")
            .current_dir(directory)
            .args(["build", "--warnings-as-errors"]),
    )?;
    let catalog_text = captured_output(
        Command::new("gleam")
            .current_dir(directory)
            .args(["run", "-m", "gwt/catalog", "--", "--json", "--position-dir"])
            .arg(run.attempts.join(".positions")),
    )?;
    let located: CatalogWithLocations =
        serde_json::from_str(&catalog_text).map_err(|source| GleamRunRefusal::Catalog {
            project: directory.to_owned(),
            source,
        })?;
    let (catalog, declarations) = located.split(directory);
    let path = run.catalogs.join(format!("{index}.json"));
    fs::write(&path, catalog_text).map_err(|source| GleamRunRefusal::Artifact { path, source })?;
    let PlannedCases { cases, tests } = plan_project(directory, &catalog, selection)?;
    let evidence = BinaryEvidence::from_catalog(
        directory.to_string(),
        CatalogFragment {
            module: directory.to_string(),
            catalog,
        },
        tests,
    );
    Ok(Project {
        directory: directory.to_owned(),
        declarations,
        cases,
        evidence,
    })
}

fn plan_project(
    directory: &Utf8Path,
    catalog: &ScenarioCatalog,
    selection: &Selection,
) -> Result<PlannedCases, GleamRunRefusal> {
    let mut cases = BTreeMap::new();
    let mut selected = Vec::new();
    let mut excluded = Vec::new();
    for section in catalog
        .features
        .iter()
        .flat_map(|feature| &feature.sections)
    {
        let scenarios = match section {
            FeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
            FeatureSection::Rule { scenarios, .. } => scenarios.as_slice(),
        };
        for scenario in scenarios {
            let (declared, run) = match &scenario.body {
                ScenarioBody::Written { cases, run, .. } => (
                    match cases {
                        ScenarioCases::Single { native_test } => {
                            vec![(scenario.behavior.clone(), native_test)]
                        }
                        ScenarioCases::Examples { rows } => rows
                            .iter()
                            .map(|row| {
                                (
                                    format!("{}/{}", scenario.behavior, row.key),
                                    &row.native_test,
                                )
                            })
                            .collect(),
                    },
                    run,
                ),
                ScenarioBody::Skipped { cases, .. } => (
                    match cases {
                        SkippedCases::Single { native_test } => {
                            vec![(scenario.behavior.clone(), native_test)]
                        }
                        SkippedCases::Examples { rows } => rows
                            .iter()
                            .map(|row| {
                                (
                                    format!("{}/{}", scenario.behavior, row.key),
                                    &row.native_test,
                                )
                            })
                            .collect(),
                    },
                    &ScenarioRun::Runs,
                ),
                ScenarioBody::ToDo => continue,
            };
            for (address, native_test) in declared {
                match (run, selection) {
                    (ScenarioRun::Skipped { .. }, _) => {
                        excluded.push((native_test.clone(), Exclusion::Ignored));
                    }
                    (ScenarioRun::Runs, Selection::Exact(target))
                        if target.case.to_string() != address
                            || target.native_test != *native_test =>
                    {
                        excluded.push((native_test.clone(), Exclusion::ScenarioFilter));
                    }
                    (
                        ScenarioRun::Runs,
                        Selection::All | Selection::Filters(_) | Selection::Exact(_),
                    ) => selected.push(native_test.clone()),
                }
                cases.insert(native_test.clone(), address);
            }
        }
    }
    if let Selection::Exact(target) = selection
        && selected.is_empty()
    {
        return Err(GleamRunRefusal::UnknownCase {
            project: directory.to_owned(),
            case: target.case.clone(),
            native_test: target.native_test.clone(),
        });
    }
    Ok(PlannedCases {
        cases,
        tests: TestSelection::from_native_cases(selected, excluded),
    })
}

fn unique_behaviors(projects: &[Project]) -> Result<(), GleamRunRefusal> {
    let mut declarations = BTreeMap::new();
    for project in projects {
        for (behavior, position) in &project.declarations {
            if let Some(first) = declarations.insert(behavior, position) {
                return Err(GleamRunRefusal::DuplicateBehavior {
                    behavior: behavior.clone(),
                    first: first.clone(),
                    second: position.clone(),
                });
            }
        }
    }
    Ok(())
}
