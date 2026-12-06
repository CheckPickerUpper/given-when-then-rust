//! The versioned metadata written to `go-run.json`.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::ScenarioCase;
use jiff::Timestamp;
use serde::{Deserialize, de::IgnoredAny};
use thiserror::Error;

use super::filter_capture::{GoFilterCaptureRefusal, read_filter_selection};
use super::{GoRunRefusal, decode_artifact};
use crate::go_catalog::{GoCatalog, GoScenarioBody};
use crate::run_facts::{
    GoInvocation, GoInvocationOutcome, GoInvocationSelection, GoSelectedCase, GoSelection,
    GoSkipPolicy, RendererSelection, RunnerExit,
};
use crate::scenario_filters::ScenarioCriterion;

#[derive(Deserialize)]
struct GoRunVersion {
    schema_version: u64,
    // Each version's capture holds one of these fields; the other belongs to the other version.
    invocations: Option<IgnoredAny>,
    arguments: Option<IgnoredAny>,
}

enum CaptureVersion {
    Native,
    Invocations,
}

#[derive(Deserialize)]
struct RunCapture<Details> {
    #[serde(flatten)]
    run: GoRun,
    #[serde(flatten)]
    details: Details,
}

#[derive(Deserialize)]
pub(super) struct NativeCapture {
    pub(super) arguments: Vec<String>,
    pub(super) selection: GoSelection,
}

pub(super) enum CaptureDetails {
    Native(NativeCapture),
    Invocations(InvocationCapture),
}

#[derive(Deserialize)]
pub(super) struct InvocationCapture {
    selection: SavedInvocationSelection,
    invocations: Vec<GoInvocation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum SavedInvocationSelection {
    Single {
        behavior: String,
    },
    Case {
        behavior: String,
        key: String,
    },
    Filters {
        criteria: Vec<ScenarioCriterion>,
        cases: Vec<GoSelectedCase>,
    },
}

pub(super) struct GoInvocationRun {
    pub(super) selection: GoInvocationSelection,
    pub(super) invocations: Vec<GoInvocation>,
}

/// Why a saved Go invocation capture cannot establish the selected cases or their execution.
#[derive(Debug, Error)]
pub enum GoInvocationCaptureRefusal {
    #[error(transparent)]
    Filters(#[from] GoFilterCaptureRefusal),
    #[error("The catalog has no Go case {case}")]
    UnknownCase { case: ScenarioCase<String> },
    #[error("The run records more than one invocation for Go package {package:?}")]
    DuplicatePackage { package: String },
    #[error(
        "Go invocations disagree with the selected packages. Missing packages {missing:?}. Unexpected packages {unexpected:?}"
    )]
    Packages {
        missing: Vec<String>,
        unexpected: Vec<String>,
    },
    #[error(
        "Go package {package:?} must start its recorded arguments with test -json, got {arguments:?}"
    )]
    Arguments {
        package: String,
        arguments: Vec<String>,
    },
    #[error("Go package {package:?} could not start, but the recorded reason is blank")]
    BlankStartReason { package: String },
    #[error("Go recorded aggregate exit {saved:?}. The package invocations give {expected:?}")]
    AggregateExit {
        saved: RunnerExit,
        expected: RunnerExit,
    },
}

#[derive(Deserialize)]
pub(super) struct GoRun {
    pub(super) workspace: Utf8PathBuf,
    pub(super) started_at: Timestamp,
    pub(super) finished_at: Timestamp,
    pub(super) packages: Vec<String>,
    pub(super) tags: String,
    pub(super) renderer: RendererSelection,
    #[serde(default)]
    pub(super) skip_policy: GoSkipPolicy,
    pub(super) exit: RunnerExit,
}

pub(super) fn read_run_capture(path: &Utf8Path) -> Result<(GoRun, CaptureDetails), GoRunRefusal> {
    let bytes = super::read_artifact(path)?;
    let GoRunVersion {
        schema_version,
        invocations,
        arguments,
    } = decode_artifact(path, &bytes)?;
    let (version, unexpected, unexpected_field) = match schema_version {
        1 => (CaptureVersion::Native, "invocations", invocations),
        2 => (CaptureVersion::Invocations, "arguments", arguments),
        _ => {
            return Err(GoRunRefusal::Version {
                path: path.to_owned(),
                version: schema_version,
            });
        }
    };
    if unexpected_field.is_some() {
        return Err(GoRunRefusal::VersionField {
            path: path.to_owned(),
            version: schema_version,
            field: unexpected,
        });
    }
    let (run, capture) = match version {
        CaptureVersion::Native => {
            let RunCapture { run, details } =
                decode_artifact::<RunCapture<NativeCapture>>(path, &bytes)?;
            if details
                .arguments
                .first()
                .is_none_or(|argument| argument != "-json")
            {
                return Err(GoRunRefusal::Arguments {
                    path: path.to_owned(),
                    arguments: details.arguments,
                });
            }
            (run, CaptureDetails::Native(details))
        }
        CaptureVersion::Invocations => {
            let RunCapture { run, details } =
                decode_artifact::<RunCapture<InvocationCapture>>(path, &bytes)?;
            (run, CaptureDetails::Invocations(details))
        }
    };
    if !run.workspace.is_absolute() {
        return Err(GoRunRefusal::Workspace {
            path: path.to_owned(),
            workspace: run.workspace,
        });
    }
    Ok((run, capture))
}

pub(super) fn read_invocation_capture(
    capture: InvocationCapture,
    catalog: &GoCatalog,
    exit: &RunnerExit,
) -> Result<GoInvocationRun, GoInvocationCaptureRefusal> {
    let (selection, packages) = match capture.selection {
        SavedInvocationSelection::Filters { criteria, cases } => {
            read_filter_selection(criteria, cases, catalog)?
        }
        SavedInvocationSelection::Single { behavior } => {
            let packages = exact_case_packages(
                catalog,
                ScenarioCase::Single {
                    behavior: &behavior,
                },
            )?;
            (GoInvocationSelection::Single { behavior }, packages)
        }
        SavedInvocationSelection::Case { behavior, key } => {
            let packages = exact_case_packages(
                catalog,
                ScenarioCase::Example {
                    behavior: &behavior,
                    key: &key,
                },
            )?;
            (GoInvocationSelection::Case { behavior, key }, packages)
        }
    };
    check_invocations(&capture.invocations, &packages, exit)?;
    Ok(GoInvocationRun {
        selection,
        invocations: capture.invocations,
    })
}

fn exact_case_packages<'catalog>(
    catalog: &'catalog GoCatalog,
    case: ScenarioCase<&str>,
) -> Result<BTreeSet<&'catalog str>, GoInvocationCaptureRefusal> {
    let behavior = match case {
        ScenarioCase::Single { behavior } | ScenarioCase::Example { behavior, .. } => behavior,
    };
    let package = catalog.scenarios().find_map(|(_, scenario)| {
        if scenario.id != behavior {
            return None;
        }
        match &scenario.body {
            GoScenarioBody::ToDo => None,
            GoScenarioBody::Written(written) => written
                .case_addresses(behavior)
                .any(|(address, _)| address == case)
                .then_some(scenario.package.as_str()),
        }
    });
    match package {
        Some(package) => Ok(BTreeSet::from([package])),
        None => Err(GoInvocationCaptureRefusal::UnknownCase { case: case.into() }),
    }
}
fn check_invocations(
    invocations: &[GoInvocation],
    expected_packages: &BTreeSet<&str>,
    exit: &RunnerExit,
) -> Result<(), GoInvocationCaptureRefusal> {
    let mut packages = BTreeSet::new();
    for invocation in invocations {
        if !packages.insert(invocation.package.as_str()) {
            return Err(GoInvocationCaptureRefusal::DuplicatePackage {
                package: invocation.package.clone(),
            });
        }
        if invocation.arguments.first().is_none_or(|arg| arg != "test")
            || invocation.arguments.get(1).is_none_or(|arg| arg != "-json")
        {
            return Err(GoInvocationCaptureRefusal::Arguments {
                package: invocation.package.clone(),
                arguments: invocation.arguments.clone(),
            });
        }
        match &invocation.outcome {
            GoInvocationOutcome::CouldNotStart { reason } if reason.trim().is_empty() => {
                return Err(GoInvocationCaptureRefusal::BlankStartReason {
                    package: invocation.package.clone(),
                });
            }
            GoInvocationOutcome::CouldNotStart { .. } | GoInvocationOutcome::Exited { .. } => {}
        }
    }
    let missing: Vec<_> = expected_packages
        .difference(&packages)
        .map(|&name| name.to_owned())
        .collect();
    let unexpected: Vec<_> = packages
        .difference(expected_packages)
        .map(|&name| name.to_owned())
        .collect();
    if !missing.is_empty() || !unexpected.is_empty() {
        return Err(GoInvocationCaptureRefusal::Packages {
            missing,
            unexpected,
        });
    }
    let expected = aggregate_exit(invocations);
    if *exit != expected {
        return Err(GoInvocationCaptureRefusal::AggregateExit {
            saved: exit.clone(),
            expected,
        });
    }
    Ok(())
}

fn aggregate_exit(invocations: &[GoInvocation]) -> RunnerExit {
    let mut first_failure = None;
    for invocation in invocations {
        match &invocation.outcome {
            GoInvocationOutcome::CouldNotStart { .. } => return RunnerExit::Code { code: 2 },
            GoInvocationOutcome::Exited {
                exit: RunnerExit::Code { code: 0 },
            } => {}
            GoInvocationOutcome::Exited { exit } => {
                first_failure.get_or_insert(exit);
            }
        }
    }
    match first_failure {
        Some(exit) => exit.clone(),
        None => RunnerExit::Code { code: 0 },
    }
}
