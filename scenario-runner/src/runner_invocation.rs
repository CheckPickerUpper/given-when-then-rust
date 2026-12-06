//! The test runner a run uses, with the arguments passed through to it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::process::Command;

use camino::Utf8PathBuf;
use cargo_metadata::Metadata;
use given_when_then::scenario_run::{
    RECORD_DIRECTORY_VARIABLE, RECORD_NEXTEST_ATTEMPT_MARKER, RECORD_NEXTEST_ATTEMPT_VARIABLE,
};
use given_when_then_report::{
    CargoTargetExecutions, ManifestReplay, NativeTest, OutputGap, RerunTarget, RunOutputs,
    RunScope, ScenarioFilters, TestRunner, TestSelection, read_junit_outputs,
    select_scenario_tests,
};
use nextest_metadata::RustBinaryId;

use crate::cargo_test_arguments::{
    CargoBuildScope, ManifestOptions, cargo_arguments_without_test_name, cargo_manifest_options,
    retained_cargo_arguments,
};
use crate::cargo_test_listing::{CargoListingPurpose, list_cargo_test_binaries};
use crate::catalog_tests::CatalogedBinary;
use crate::libtest_arguments::{append_libtest_exact_names, libtest_arguments_without_test_names};
use crate::nextest_arguments::{
    ArchiveExtraction, nextest_arguments_for_scenarios, nextest_manifest_options,
    prepare_archive_extraction, retained_nextest_arguments,
};
use crate::nextest_listing::list_nextest_binaries;
use crate::nextest_tool_config::{tool_config_arguments, write_nextest_tool_config};
use crate::rerun_invocation::{cargo_target_arguments, rerun_arguments, verify_rerun_selection};
use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;
use crate::workspace_manifest::rerun_paths;

/// The native runner with its original arguments or a selected case to rerun.
pub(crate) struct RunnerInvocation {
    arguments: InvocationArguments,
    runner: Runner,
}

/// The runner arguments used to discover tests and catalogs before execution.
pub(crate) struct RunnerCommands<'invocation> {
    invocation: &'invocation RunnerInvocation,
    arguments: Cow<'invocation, [String]>,
    archive_arguments: Vec<String>,
}

/// The verified commands to run after discovery.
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

impl TryFrom<TestRunner> for CargoRunner {
    type Error = RunRefusal;

    fn try_from(runner: TestRunner) -> Result<Self, Self::Error> {
        match runner {
            TestRunner::CargoTest => Ok(Self::Test),
            TestRunner::Nextest => Ok(Self::Nextest),
            TestRunner::Go => Err(RunRefusal::GoRerun),
            TestRunner::Lune => Err(RunRefusal::LuauRerun),
            TestRunner::Gleam => Err(RunRefusal::GleamCargoRunner),
            TestRunner::Odin => Err(RunRefusal::OdinCargoRunner),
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

/// A test binary the runner listed: where it is, where it runs, its selection, and
/// the catalog tests it holds.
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

    fn cargo_runner(&self) -> CargoRunner {
        match self.runner {
            Runner::Nextest => CargoRunner::Nextest,
            Runner::CargoTest { .. } => CargoRunner::Test,
        }
    }

    pub(crate) fn test_runner(&self) -> TestRunner {
        match self.cargo_runner() {
            CargoRunner::Test => TestRunner::CargoTest,
            CargoRunner::Nextest => TestRunner::Nextest,
        }
    }

    /// Reads the explicit manifest and Cargo config options used to build the tests.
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

    /// Renders the arguments for initial discovery.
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

    /// Prepares the run directory for the runner: nextest reads a tool config that writes its
    /// JUnit report there.
    pub(crate) fn prepare(&self, run: &RunDirectory) -> Result<(), RunRefusal> {
        match self.runner {
            Runner::Nextest => write_nextest_tool_config(run),
            Runner::CargoTest { .. } => Ok(()),
        }
    }

    /// What each test printed during the run, or why the run has none.
    pub(crate) fn outputs(&self, run: &RunDirectory) -> RunOutputs {
        match self.runner {
            Runner::Nextest => read_junit_outputs(&run.junit),
            Runner::CargoTest { .. } => RunOutputs::NotCaptured {
                reason: OutputGap::CargoTest,
            },
        }
    }
}

pub(crate) fn invocation_scope(
    invocation: &RunnerInvocation,
    cargo_targets: Option<CargoTargetExecutions>,
) -> RunScope {
    match &invocation.arguments {
        InvocationArguments::Original { filters, .. } => match filters {
            Some(filters) => RunScope::Filtered {
                filters: filters.clone(),
                cargo_targets: cargo_targets.map(Box::new),
            },
            None => RunScope::Original,
        },
        InvocationArguments::Rerun { target, .. } => RunScope::Rerun {
            target: target.clone(),
        },
    }
}

impl RunnerCommands<'_> {
    fn execution_arguments(&self) -> impl Iterator<Item = &String> {
        self.archive_arguments.iter().chain(self.arguments.iter())
    }

    /// Builds the tests and lists every test binary with the run's selection.
    pub(crate) fn discover(
        &self,
        metadata: &Metadata,
        run: &RunDirectory,
    ) -> Result<RunnerDiscovery, RunRefusal> {
        let discovery = match self.invocation.runner {
            Runner::Nextest => RunnerDiscovery {
                binaries: list_nextest_binaries(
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
                let listing = list_cargo_test_binaries(
                    metadata,
                    cargo_arguments(&self.arguments),
                    test_binary_arguments(&self.arguments),
                    purpose,
                )?;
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

    /// Renders the run command after confirming any domain selection against the native runner.
    pub(crate) fn into_execution(
        mut self,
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
            | InvocationArguments::Rerun { .. } => return Ok(self.single_execution(run)),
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
                    return self
                        .cargo_target_executions(metadata, run, filters, selected, binaries);
                }
                let arguments = cargo_arguments_for_scenarios(
                    &self.arguments,
                    CargoBuildScope::Original,
                    names,
                )?;
                let listed = list_cargo_selection(metadata, &arguments)?;
                verify_scenario_tests(filters, &arguments, selected, &listed)?;
                self.arguments = Cow::Owned(arguments);
            }
        }
        Ok(self.single_execution(run))
    }

    fn cargo_target_executions(
        &self,
        metadata: &Metadata,
        run: &RunDirectory,
        filters: &ScenarioFilters,
        selected: BTreeSet<NativeTest>,
        binaries: &[CatalogedBinary],
    ) -> Result<RunnerExecution, RunRefusal> {
        let mut targets = BTreeMap::<RustBinaryId, BTreeSet<NativeTest>>::new();
        for test in selected {
            targets.entry(test.binary.clone()).or_default().insert(test);
        }
        let original_binaries: BTreeMap<_, _> = binaries
            .iter()
            .map(|binary| (binary.evidence.id.as_str(), &binary.path))
            .collect();
        let mut commands = Vec::new();
        for (binary, tests) in targets {
            let arguments = cargo_arguments_for_scenarios(
                &self.arguments,
                CargoBuildScope::Target {
                    package: binary.components().package_name,
                    arguments: cargo_target_arguments(&binary)?,
                },
                tests.iter().map(|test| test.name.as_str()),
            )?;
            let listed = list_cargo_selection(metadata, &arguments).map_err(|source| {
                RunRefusal::ScenarioCargoScope {
                    binary: binary.clone(),
                    arguments: self.arguments.to_vec(),
                    source: Box::new(source),
                }
            })?;
            verify_scenario_tests(filters, &arguments, tests, &listed)?;
            for scoped in &listed {
                if let Some(original) = original_binaries.get(scoped.id.as_str())
                    && **original != scoped.path
                {
                    return Err(RunRefusal::ScenarioCargoBinaryChanged {
                        binary: scoped.id.clone(),
                        original: (*original).clone(),
                        scoped: scoped.path.clone(),
                    });
                }
            }
            commands.push(ScopedCargoCommand {
                binary,
                command: self.run_command_with_arguments(run, &arguments),
            });
        }
        Ok(RunnerExecution::CargoTargets {
            commands,
            original_arguments: self.arguments.to_vec(),
        })
    }

    fn single_execution(self, run: &RunDirectory) -> RunnerExecution {
        RunnerExecution::Single {
            command: self.run_command(run),
            arguments: self.arguments.into_owned(),
        }
    }

    /// The command that runs the selected tests once, saving attempts in the run directory.
    fn run_command(&self, run: &RunDirectory) -> Command {
        self.run_command_with_arguments(run, &self.arguments)
    }

    fn run_command_with_arguments(&self, run: &RunDirectory, arguments: &[String]) -> Command {
        let mut command = cargo();
        command.args(self.invocation.test_runner().command().iter().skip(1));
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

fn list_cargo_selection(
    metadata: &Metadata,
    arguments: &[String],
) -> Result<Vec<ListedBinary>, RunRefusal> {
    Ok(list_cargo_test_binaries(
        metadata,
        cargo_arguments(arguments),
        test_binary_arguments(arguments),
        CargoListingPurpose::Selection,
    )?
    .binaries)
}

fn verify_scenario_tests(
    filters: &ScenarioFilters,
    arguments: &[String],
    mut missing: BTreeSet<NativeTest>,
    listed: &[ListedBinary],
) -> Result<(), RunRefusal> {
    let unexpected: Vec<_> = listed_native_tests(listed)
        .filter(|test| !missing.remove(test))
        .collect();
    if !missing.is_empty() || !unexpected.is_empty() {
        return Err(RunRefusal::ScenarioFilterMismatch {
            filters: Box::new(filters.clone()),
            missing: missing.into_iter().collect(),
            unexpected,
            arguments: arguments.to_vec(),
        });
    }
    Ok(())
}

pub(crate) fn listed_native_tests(binaries: &[ListedBinary]) -> impl Iterator<Item = NativeTest> {
    binaries.iter().flat_map(|binary| {
        binary
            .selection
            .selected_test_names()
            .map(|name| NativeTest {
                binary: binary.id.clone(),
                name: name.to_owned(),
            })
    })
}

fn cargo_arguments_for_scenarios<'name>(
    arguments: &[String],
    scope: CargoBuildScope<'_>,
    names: impl IntoIterator<Item = &'name str>,
) -> Result<Vec<String>, RunRefusal> {
    let mut retained = cargo_arguments_without_test_name(cargo_arguments(arguments), scope)?;
    retained.push("--".to_owned());
    retained.extend(libtest_arguments_without_test_names(
        test_binary_arguments(arguments),
    )?);
    append_libtest_exact_names(&mut retained, names);
    Ok(retained)
}

/// The `cargo test` arguments before the first `--`, which are Cargo's.
pub(crate) fn cargo_arguments(arguments: &[String]) -> &[String] {
    arguments
        .splitn(2, |argument| argument == "--")
        .next()
        .unwrap_or_default()
}

/// The `cargo test` arguments after the first `--`, which go to each test binary.
pub(crate) fn test_binary_arguments(arguments: &[String]) -> &[String] {
    arguments
        .splitn(2, |argument| argument == "--")
        .nth(1)
        .unwrap_or_default()
}

/// The Cargo that started this subcommand, or the one on the path.
pub(crate) fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")))
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::RunnerInvocation;
    use crate::run_directory::RunDirectory;

    fn run_directory() -> RunDirectory {
        RunDirectory {
            id: "run".to_owned(),
            root: Utf8PathBuf::from("run"),
            attempts: Utf8PathBuf::from("run/attempts"),
            catalogs: Utf8PathBuf::from("run/catalogs"),
            junit: Utf8PathBuf::from("run/junit.xml"),
            nextest_tool_config: Utf8PathBuf::from("run/nextest-tool-config.toml"),
        }
    }

    #[test]
    fn nextest_runs_every_selected_test_after_a_failure() {
        let invocation =
            RunnerInvocation::nextest(vec!["--package".to_owned(), "checkout".to_owned()]);
        let run = run_directory();
        let commands = invocation
            .commands(&run)
            .expect("The original arguments are available");
        let command = commands.run_command(&run);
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
            let command = commands.run_command(&run);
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
