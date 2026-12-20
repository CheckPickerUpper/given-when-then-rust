use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::process::Command;

use camino::Utf8PathBuf;
use cargo_metadata::Metadata;
use given_when_then::scenario_run::{
    RECORD_DIRECTORY_VARIABLE, RECORD_NEXTEST_ATTEMPT_MARKER, RECORD_NEXTEST_ATTEMPT_VARIABLE,
};
use nextest_metadata::RustBinaryId;

use crate::cargo_test_arguments::{
    CargoBuildScope, ManifestOptions, cargo_manifest_options, retained_cargo_arguments,
};
use crate::cargo_test_listing::{
    CargoListingPurpose, CargoListingRequest, list_cargo_test_binaries,
};
use crate::catalog_tests::CatalogedBinary;
use crate::junit_output::{OutputGap, RunOutputs, read_junit_outputs};
use crate::nextest_arguments::{
    ArchiveExtraction, nextest_arguments_for_scenarios, nextest_manifest_options,
    prepare_archive_extraction, retained_nextest_arguments,
};
use crate::nextest_listing::list_nextest_binaries;
use crate::nextest_tool_config::{tool_config_arguments, write_nextest_tool_config};
use crate::rerun_invocation::{rerun_arguments, verify_rerun_selection};
use crate::run_directory::RunDirectory;
use crate::run_input_wire::AppliedFilters;
use crate::run_refusal::RunRefusal;
use crate::rust_metadata::ManifestReplay;
use crate::saved_report_rerun::RerunTarget;
use crate::scenario_execution::{
    cargo_arguments_for_scenarios, cargo_target_executions, list_cargo_selection,
    verify_scenario_tests,
};
use crate::scenario_filters::{ScenarioFilters, select_scenario_tests};
use crate::test_selection::{NativeTest, TestSelection};
use crate::workspace_manifest::rerun_paths;

pub(crate) struct CargoTool {
    executable: OsString,
}

impl CargoTool {
    #[must_use]
    pub(crate) fn new(executable: OsString) -> Self {
        Self { executable }
    }

    #[must_use]
    pub(crate) fn executable(&self) -> &OsStr {
        self.executable.as_os_str()
    }

    #[must_use]
    pub(crate) fn command(&self) -> Command {
        Command::new(&self.executable)
    }
}

pub(crate) struct RunnerInvocation {
    arguments: InvocationArguments,
    runner: Runner,
}

pub(crate) struct RunnerCommands<'invocation> {
    invocation: &'invocation RunnerInvocation,
    arguments: Cow<'invocation, [String]>,
    archive_arguments: Vec<String>,
}

pub(crate) enum RunnerExecution {
    Single {
        command: Command,
        arguments: Vec<String>,
    },
    CargoTargets {
        commands: Vec<ScopedCargoCommand>,
        original_arguments: Vec<String>,
    },
}

pub(crate) struct ScopedCargoCommand {
    pub(crate) binary: RustBinaryId,
    pub(crate) command: Command,
}

pub(crate) struct RunnerDiscovery {
    pub(crate) binaries: Vec<ListedBinary>,
    pub(crate) eligible_cargo_tests: BTreeSet<NativeTest>,
}

enum InvocationArguments {
    Original {
        arguments: Vec<String>,
        filters: Option<ScenarioFilters>,
    },
    Rerun {
        build_arguments: Vec<String>,
        target: RerunTarget,
        archive: ArchiveExtraction,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum CargoRunner {
    Test,
    Nextest,
}

impl CargoRunner {
    fn subcommand_arguments(self) -> &'static [&'static str] {
        match self {
            Self::Test => &["test"],
            Self::Nextest => &["nextest", "run"],
        }
    }
}

enum Runner {
    Nextest,
    CargoTest { failure_policy: FailurePolicy },
}

enum FailurePolicy {
    AddNoFailFast,
    UserProvided,
}

pub(crate) struct ListedBinary {
    pub(crate) id: RustBinaryId,
    pub(crate) path: Utf8PathBuf,
    pub(crate) cwd: Utf8PathBuf,
    pub(crate) selection: TestSelection,
    pub(crate) catalog_tests: Vec<String>,
}

impl RunnerInvocation {
    pub(crate) fn nextest(arguments: Vec<String>) -> Self {
        Self::original(CargoRunner::Nextest, arguments, None)
    }

    pub(crate) fn cargo_test(arguments: Vec<String>) -> Self {
        Self::original(CargoRunner::Test, arguments, None)
    }

    pub(crate) fn filtered(
        runner: CargoRunner,
        arguments: Vec<String>,
        filters: ScenarioFilters,
    ) -> Self {
        Self::original(runner, arguments, Some(filters))
    }

    fn original(
        runner: CargoRunner,
        arguments: Vec<String>,
        filters: Option<ScenarioFilters>,
    ) -> Self {
        let runner = match runner {
            CargoRunner::Nextest => Runner::Nextest,
            CargoRunner::Test => {
                let failure_policy = match cargo_arguments(&arguments)
                    .iter()
                    .position(|argument| argument == "--no-fail-fast")
                {
                    Some(_) => FailurePolicy::UserProvided,
                    None => FailurePolicy::AddNoFailFast,
                };
                Runner::CargoTest { failure_policy }
            }
        };
        Self {
            arguments: InvocationArguments::Original { arguments, filters },
            runner,
        }
    }

    pub(crate) fn rerun(
        runner: CargoRunner,
        saved_arguments: &[String],
        manifest: &ManifestReplay,
        target: RerunTarget,
    ) -> Result<Self, RunRefusal> {
        let saved_options = cargo_arguments(saved_arguments);
        let replay = rerun_paths(manifest)?;
        let (runner, build_arguments, archive) = match runner {
            CargoRunner::Test => (
                Runner::CargoTest {
                    failure_policy: FailurePolicy::AddNoFailFast,
                },
                retained_cargo_arguments(saved_options, &replay)?,
                ArchiveExtraction::Unneeded,
            ),
            CargoRunner::Nextest => {
                let saved = retained_nextest_arguments(saved_options, &replay)?;
                (Runner::Nextest, saved.arguments, saved.archive)
            }
        };
        Ok(Self {
            runner,
            arguments: InvocationArguments::Rerun {
                build_arguments,
                target,
                archive,
            },
        })
    }

    #[must_use]
    pub(crate) fn cargo_runner(&self) -> CargoRunner {
        match self.runner {
            Runner::Nextest => CargoRunner::Nextest,
            Runner::CargoTest { .. } => CargoRunner::Test,
        }
    }

    #[must_use]
    pub(crate) fn applied_filters(&self) -> Option<AppliedFilters> {
        match &self.arguments {
            InvocationArguments::Original { filters, .. } => {
                filters.as_ref().map(ScenarioFilters::to_applied_filters)
            }
            InvocationArguments::Rerun { .. } => None,
        }
    }

    pub(crate) fn manifest_options(&self) -> Result<Option<ManifestOptions>, RunRefusal> {
        let arguments = match &self.arguments {
            InvocationArguments::Original { arguments, .. } => cargo_arguments(arguments),
            InvocationArguments::Rerun {
                build_arguments, ..
            } => build_arguments.as_slice(),
        };
        match self.cargo_runner() {
            CargoRunner::Test => cargo_manifest_options(arguments),
            CargoRunner::Nextest => nextest_manifest_options(arguments),
        }
    }

    pub(crate) fn commands(&self, run: &RunDirectory) -> Result<RunnerCommands<'_>, RunRefusal> {
        let arguments = match &self.arguments {
            InvocationArguments::Original { arguments, .. } => Cow::Borrowed(arguments.as_slice()),
            InvocationArguments::Rerun {
                build_arguments,
                target,
                ..
            } => Cow::Owned(rerun_arguments(
                self.cargo_runner(),
                build_arguments,
                target,
            )?),
        };
        let archive_arguments = match &self.arguments {
            InvocationArguments::Original { .. }
            | InvocationArguments::Rerun {
                archive: ArchiveExtraction::Unneeded,
                ..
            } => Vec::new(),
            InvocationArguments::Rerun {
                archive: ArchiveExtraction::ExtractInRunDirectory,
                ..
            } => prepare_archive_extraction(run)?,
        };
        Ok(RunnerCommands {
            invocation: self,
            arguments,
            archive_arguments,
        })
    }

    pub(crate) fn prepare(&self, run: &RunDirectory) -> Result<(), RunRefusal> {
        match self.runner {
            Runner::Nextest => write_nextest_tool_config(run),
            Runner::CargoTest { .. } => Ok(()),
        }
    }

    pub(crate) fn outputs(&self, run: &RunDirectory) -> RunOutputs {
        match self.runner {
            Runner::Nextest => read_junit_outputs(&run.junit),
            Runner::CargoTest { .. } => RunOutputs::NotCaptured {
                reason: OutputGap::CargoTest,
            },
        }
    }
}

impl RunnerCommands<'_> {
    fn execution_arguments(&self) -> impl Iterator<Item = &String> {
        self.archive_arguments.iter().chain(self.arguments.iter())
    }

    pub(crate) fn discover(
        &self,
        cargo_tool: &CargoTool,
        metadata: &Metadata,
        run: &RunDirectory,
    ) -> Result<RunnerDiscovery, RunRefusal> {
        let discovery = match self.invocation.runner {
            Runner::Nextest => RunnerDiscovery {
                binaries: list_nextest_binaries(
                    cargo_tool,
                    self.execution_arguments(),
                    &run.nextest_tool_config,
                )?,
                eligible_cargo_tests: BTreeSet::new(),
            },
            Runner::CargoTest { .. } => {
                let purpose = match &self.invocation.arguments {
                    InvocationArguments::Original {
                        filters: Some(_), ..
                    } => CargoListingPurpose::ScenarioDiscovery,
                    InvocationArguments::Original { filters: None, .. }
                    | InvocationArguments::Rerun { .. } => CargoListingPurpose::Selection,
                };
                let listing = list_cargo_test_binaries(&CargoListingRequest {
                    cargo_tool,
                    metadata,
                    cargo_arguments: cargo_arguments(&self.arguments),
                    test_binary_arguments: test_binary_arguments(&self.arguments),
                    purpose,
                })?;
                RunnerDiscovery {
                    binaries: listing.binaries,
                    eligible_cargo_tests: listing.eligible_tests,
                }
            }
        };
        match &self.invocation.arguments {
            InvocationArguments::Original { .. } => {}
            InvocationArguments::Rerun { target, .. } => {
                verify_rerun_selection(target, &discovery.binaries)?;
            }
        }
        Ok(discovery)
    }

    pub(crate) fn into_execution(
        mut self,
        cargo_tool: &CargoTool,
        metadata: &Metadata,
        run: &RunDirectory,
        binaries: &mut [CatalogedBinary],
        eligible_cargo_tests: &BTreeSet<NativeTest>,
    ) -> Result<RunnerExecution, RunRefusal> {
        let filters = match &self.invocation.arguments {
            InvocationArguments::Original {
                filters: Some(filters),
                ..
            } => filters,
            InvocationArguments::Original { filters: None, .. }
            | InvocationArguments::Rerun { .. } => {
                return Ok(self.single_execution(cargo_tool, run));
            }
        };
        let selected = select_scenario_tests(
            filters,
            binaries.iter_mut().map(|binary| &mut binary.evidence),
        )
        .map_err(|source| RunRefusal::ScenarioFilterSelection {
            arguments: self.arguments.to_vec(),
            source,
        })?;

        let selected = selected.into_tests();
        match self.invocation.runner {
            Runner::Nextest => {
                let arguments = nextest_arguments_for_scenarios(&self.arguments, &selected)?;
                let listed = list_nextest_binaries(
                    cargo_tool,
                    self.archive_arguments.iter().chain(&arguments),
                    &run.nextest_tool_config,
                )?;
                verify_scenario_tests(filters, &arguments, selected, &listed)?;
                self.arguments = Cow::Owned(arguments);
            }
            Runner::CargoTest { .. } => {
                let names: BTreeSet<_> = selected.iter().map(|test| test.name.as_str()).collect();
                let unscoped_matches = eligible_cargo_tests
                    .iter()
                    .filter(|test| names.contains(test.name.as_str()));
                if !unscoped_matches.eq(&selected) {
                    return cargo_target_executions(
                        &self, cargo_tool, metadata, run, filters, selected, binaries,
                    );
                }
                let arguments = cargo_arguments_for_scenarios(
                    &self.arguments,
                    CargoBuildScope::Original,
                    names,
                )?;
                let listed = list_cargo_selection(cargo_tool, metadata, &arguments)?;
                verify_scenario_tests(filters, &arguments, selected, &listed)?;
                self.arguments = Cow::Owned(arguments);
            }
        }
        Ok(self.single_execution(cargo_tool, run))
    }

    pub(crate) fn raw_arguments(&self) -> &[String] {
        &self.arguments
    }

    fn single_execution(self, cargo_tool: &CargoTool, run: &RunDirectory) -> RunnerExecution {
        RunnerExecution::Single {
            command: self.run_command(cargo_tool, run),
            arguments: self.arguments.into_owned(),
        }
    }

    fn run_command(&self, cargo_tool: &CargoTool, run: &RunDirectory) -> Command {
        self.run_command_with_arguments(cargo_tool, run, &self.arguments)
    }

    pub(crate) fn run_command_with_arguments(
        &self,
        cargo_tool: &CargoTool,
        run: &RunDirectory,
        arguments: &[String],
    ) -> Command {
        let mut command = cargo_tool.command();
        command.args(self.invocation.cargo_runner().subcommand_arguments());
        match &self.invocation.runner {
            Runner::Nextest => {
                command
                    .args(tool_config_arguments(&run.nextest_tool_config))
                    .arg("--no-fail-fast")
                    .env(
                        RECORD_NEXTEST_ATTEMPT_VARIABLE,
                        RECORD_NEXTEST_ATTEMPT_MARKER,
                    );
            }
            Runner::CargoTest { failure_policy } => {
                command.env_remove(RECORD_NEXTEST_ATTEMPT_VARIABLE);
                match failure_policy {
                    FailurePolicy::AddNoFailFast => {
                        command.arg("--no-fail-fast");
                    }
                    FailurePolicy::UserProvided => {}
                }
            }
        }
        command
            .args(self.archive_arguments.iter().chain(arguments))
            .env(RECORD_DIRECTORY_VARIABLE, &run.attempts);
        command
    }
}

pub(crate) fn cargo_arguments(arguments: &[String]) -> &[String] {
    match arguments.splitn(2, |argument| argument == "--").next() {
        Some(before) => before,
        None => &[],
    }
}

pub(crate) fn test_binary_arguments(arguments: &[String]) -> &[String] {
    match arguments.splitn(2, |argument| argument == "--").nth(1) {
        Some(after) => after,
        None => &[],
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use camino::Utf8PathBuf;

    use super::{CargoTool, RunnerInvocation};
    use crate::run_directory::RunDirectory;

    fn test_cargo() -> CargoTool {
        CargoTool::new(OsString::from("cargo"))
    }

    fn run_directory() -> RunDirectory {
        RunDirectory {
            id: "run".to_owned(),
            root: Utf8PathBuf::from("run"),
            attempts: Utf8PathBuf::from("run/attempts"),
            catalogs: Utf8PathBuf::from("run/catalogs"),
            junit: Utf8PathBuf::from("run/junit.xml"),
            nextest_tool_config: Utf8PathBuf::from("run/nextest-tool-config.toml"),
            run_input: Utf8PathBuf::from("run/run-input.json"),
        }
    }

    #[test]
    fn nextest_runs_every_selected_test_after_a_failure() {
        let cargo = test_cargo();
        let invocation =
            RunnerInvocation::nextest(vec!["--package".to_owned(), "checkout".to_owned()]);
        let run = run_directory();
        let commands = invocation
            .commands(&run)
            .expect("The original arguments are available");
        let command = commands.run_command(&cargo, &run);
        assert_eq!(
            command
                .get_args()
                .filter(|argument| *argument == "--no-fail-fast")
                .count(),
            1
        );
    }

    #[test]
    fn cargo_test_runs_once_with_the_users_failure_policy() {
        let cargo = test_cargo();
        for arguments in [
            vec!["--package", "checkout"],
            vec!["--no-fail-fast", "--package", "checkout"],
            vec!["--package", "checkout", "--", "--exact", "--no-fail-fast"],
        ] {
            let invocation =
                RunnerInvocation::cargo_test(arguments.into_iter().map(str::to_owned).collect());
            let run = run_directory();
            let commands = invocation
                .commands(&run)
                .expect("The original arguments are available");
            let command = commands.run_command(&cargo, &run);
            assert_eq!(
                command
                    .get_args()
                    .take_while(|argument| *argument != "--")
                    .filter(|argument| *argument == "--no-fail-fast")
                    .count(),
                1
            );
        }
    }
}
