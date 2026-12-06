//! The saved case identity and the command that opens its report and runs it again.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::ScenarioRun;
use given_when_then::scenario_run::ScenarioCase;
use nextest_metadata::RustBinaryId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::report_text::{ShellWordRefusal, shell_command_line};
use super::run_facts::{
    GoRunContext, GoSkipPolicy, RendererSelection, RunFacts, RunIdentity, RunScope, TestRunner,
    go_run_context,
};
use super::run_report::{
    CasePlace, CaseSection, LocatedCaseKind, ReportCase, RunReport, WrittenCase, located_identity,
    scenario_case,
};

/// A uniquely identified case and the native test recorded for it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RerunTarget {
    pub case: ScenarioCase<String>,
    pub binary: RustBinaryId,
    pub native_test: String,
}

/// Where the saved report places a case with the requested key.
#[derive(Debug)]
pub struct SavedCaseLocation {
    pub feature: String,
    pub rule: Option<String>,
    pub scenario: String,
}

impl From<CasePlace<'_>> for SavedCaseLocation {
    fn from(place: CasePlace<'_>) -> Self {
        let rule = match place.section {
            CaseSection::Feature => None,
            CaseSection::Rule { name } => Some(name.to_owned()),
        };
        Self {
            feature: place.feature.to_owned(),
            rule,
            scenario: place.scenario.sentence.clone(),
        }
    }
}

impl fmt::Display for SavedCaseLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Feature {:?}", self.feature)?;
        if let Some(rule) = &self.rule {
            write!(formatter, " / Rule {rule:?}")?;
        }
        write!(formatter, " / {:?}", self.scenario)
    }
}

/// Why a saved case key could not identify one native test.
#[derive(Debug, Error)]
pub enum RerunTargetRefusal {
    #[error("Odin case reruns are not available for {key:?}")]
    OdinRerun { key: String },
    #[error("Run this case from {workspace}: {command}")]
    WorkspaceCommand { workspace: String, command: String },
    #[error("Cannot quote the rerun command for {key:?} from {workspace}: {source}")]
    WorkspaceCommandWord {
        workspace: String,
        key: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("The run did not record the workspace and arguments needed to rerun {key:?}")]
    MissingWorkspaceScope { key: String },
    #[error("The saved report has no case {key:?}")]
    Unknown { key: String },
    #[error("The saved report has multiple cases named {key:?}: {}", case_locations(.locations))]
    Ambiguous {
        key: String,
        locations: Vec<SavedCaseLocation>,
    },
    #[error("Case {key:?} in {location} has no native test")]
    NoNativeTest {
        key: String,
        location: SavedCaseLocation,
    },
}

impl RunReport {
    /// Finds the native test for one exact, stable case key in this report.
    ///
    /// # Errors
    /// Refuses unknown or ambiguous keys and cases without a native test.
    /// A Go case returns the command that reruns it through `gwt test`.
    pub fn rerun_target(&self, key: &str) -> Result<RerunTarget, RerunTargetRefusal> {
        let mut matches = self
            .located_cases()
            .into_iter()
            .filter(|located| located_identity(located).to_string() == key);
        let Some(first) = matches.next() else {
            return Err(RerunTargetRefusal::Unknown {
                key: key.to_owned(),
            });
        };
        if let Some(second) = matches.next() {
            let locations = [first, second]
                .into_iter()
                .chain(matches)
                .map(|located| located.place.into())
                .collect();
            return Err(RerunTargetRefusal::Ambiguous {
                key: key.to_owned(),
                locations,
            });
        }
        let no_test = || RerunTargetRefusal::NoNativeTest {
            key: key.to_owned(),
            location: first.place.into(),
        };
        let (written, case) = match first.case {
            LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => return Err(no_test()),
            LocatedCaseKind::Written { written, case } => (written, case),
        };
        let Some(target) = native_target(case.report_case()) else {
            return Err(no_test());
        };
        match self.run.runner {
            TestRunner::CargoTest | TestRunner::Nextest | TestRunner::Gleam => Ok(RerunTarget {
                case: located_identity(&first).into(),
                binary: RustBinaryId::new(&target.binary),
                native_test: target.native_test.clone(),
            }),
            TestRunner::Go | TestRunner::Lune => Err(workspace_rerun_refusal(
                &self.run.identity,
                key,
                &written.run,
            )),
            TestRunner::Odin => Err(RerunTargetRefusal::OdinRerun {
                key: key.to_owned(),
            }),
        }
    }
}

fn workspace_rerun_refusal(
    identity: &RunIdentity,
    key: &str,
    disposition: &ScenarioRun,
) -> RerunTargetRefusal {
    let Some((workspace, command)) = workspace_rerun(identity, key, disposition) else {
        return RerunTargetRefusal::MissingWorkspaceScope {
            key: key.to_owned(),
        };
    };
    match command {
        Ok(command) => RerunTargetRefusal::WorkspaceCommand {
            workspace: workspace.to_owned(),
            command,
        },
        Err(source) => RerunTargetRefusal::WorkspaceCommandWord {
            workspace: workspace.to_owned(),
            key: key.to_owned(),
            source: Box::new(source),
        },
    }
}

/// The workspace and the command that run one case again, for a runner whose report records its
/// own command instead of `cargo given-when-then rerun`.
fn workspace_rerun<'run>(
    identity: &'run RunIdentity,
    key: &str,
    disposition: &ScenarioRun,
) -> Option<(&'run str, Result<String, ShellWordRefusal>)> {
    if let Some((workspace, context)) = go_run_context(identity) {
        return Some((workspace, go_rerun_command(context, key, disposition)));
    }
    match identity {
        RunIdentity::Recorded {
            workspace,
            scope: RunScope::Luau(scope),
            ..
        } => Some((
            workspace,
            shell_command_line(
                scope
                    .rerun_words(workspace, key, disposition)
                    .iter()
                    .map(String::as_str),
            ),
        )),
        RunIdentity::Recorded {
            scope:
                RunScope::Original
                | RunScope::Filtered { .. }
                | RunScope::Rerun { .. }
                | RunScope::Go(_)
                | RunScope::GoInvocations(_),
            ..
        }
        | RunIdentity::NotRecorded => None,
    }
}

fn go_rerun_command(
    context: &GoRunContext,
    key: &str,
    disposition: &ScenarioRun,
) -> Result<String, ShellWordRefusal> {
    let tags = ["-tags", context.tags.as_str()]
        .into_iter()
        .filter(|_| !context.tags.is_empty());
    let renderer = match &context.renderer {
        RendererSelection::OnPath => None,
        RendererSelection::Explicit { executable } => Some(["-renderer", executable.as_str()]),
    };
    let command = shell_command_line(
        ["gwt", "test", "-case", key]
            .into_iter()
            .chain(tags)
            .chain(renderer.into_iter().flatten())
            .chain(context.packages.iter().map(String::as_str)),
    )?;
    let policy = match disposition {
        ScenarioRun::Runs => context.skip_policy,
        ScenarioRun::Skipped { .. } => GoSkipPolicy::IncludeAuthored,
    };
    match policy.environment() {
        None => Ok(command),
        Some(environment) => Ok(format!("{environment} {command}")),
    }
}

fn case_locations(locations: &[SavedCaseLocation]) -> String {
    locations
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn native_target(case: &ReportCase) -> Option<&ReportCase> {
    match (case.binary.as_str(), case.native_test.as_str()) {
        ("", _) | (_, "") => None,
        _ => Some(case),
    }
}

pub(super) enum RerunCommand<'report> {
    Ready {
        text: String,
        origin: RerunOrigin<'report>,
    },
    NoTest,
    Unavailable {
        reason: RerunCommandRefusal,
    },
}

/// Where the rerun command is typed: anywhere, for `cargo given-when-then rerun`, or in the run's
/// workspace, for a runner that records its own command.
pub(super) enum RerunOrigin<'report> {
    Cargo,
    Workspace { workspace: &'report str },
}

#[derive(Debug, Error)]
pub(super) enum RerunCommandRefusal {
    #[error("Odin case reruns are not available for {key:?}")]
    OdinRerun { key: String },
    #[error("The run did not record the workspace and arguments needed to rerun {key:?}")]
    MissingWorkspaceScope { key: String },
    #[error("Case {key:?} has no native test")]
    NoNativeTest { key: String },
    #[error("Cannot quote the rerun command for {key:?} from {report_json:?}: {source}")]
    Shell {
        key: String,
        report_json: Utf8PathBuf,
        #[source]
        source: ShellWordRefusal,
    },
}

pub(super) fn rerun_command<'report>(
    run: &'report RunFacts,
    report_json: &Utf8Path,
    behavior: &str,
    case: &WrittenCase<'_>,
    disposition: &ScenarioRun,
) -> RerunCommand<'report> {
    let key = scenario_case(behavior, case).to_string();
    if native_target(case.report_case()).is_none() {
        return RerunCommand::Unavailable {
            reason: RerunCommandRefusal::NoNativeTest { key },
        };
    }
    let (result, origin) = match run.runner {
        TestRunner::Odin => {
            return RerunCommand::Unavailable {
                reason: RerunCommandRefusal::OdinRerun { key },
            };
        }
        TestRunner::Go | TestRunner::Lune => {
            let Some((workspace, command)) = workspace_rerun(&run.identity, &key, disposition)
            else {
                return RerunCommand::Unavailable {
                    reason: RerunCommandRefusal::MissingWorkspaceScope { key },
                };
            };
            (command, RerunOrigin::Workspace { workspace })
        }
        TestRunner::CargoTest | TestRunner::Nextest | TestRunner::Gleam => (
            shell_command_line([
                "cargo",
                "given-when-then",
                "rerun",
                "--from",
                report_json.as_str(),
                "--case",
                &key,
            ]),
            RerunOrigin::Cargo,
        ),
    };
    match result {
        Ok(text) => RerunCommand::Ready { text, origin },
        Err(source) => RerunCommand::Unavailable {
            reason: RerunCommandRefusal::Shell {
                key,
                report_json: report_json.to_owned(),
                source,
            },
        },
    }
}
