//! `cargo given-when-then`: run a workspace's tests once and write its scenario report.

mod binary_digest;
mod cargo_test_arguments;
mod cargo_test_listing;
mod catalog_tests;
mod compare;
mod gleam_run;
mod libtest_arguments;
mod nextest_arguments;
mod nextest_listing;
mod nextest_tool_config;
mod odin_run;
mod report_opening;
mod report_run;
mod rerun_invocation;
mod run_directory;
mod run_provenance;
mod run_refusal;
mod runner_invocation;
mod settings_file;
mod source_revision;
mod workspace_manifest;

use std::ffi::OsString;
use std::fmt::Display;
use std::process::ExitCode;

use camino::Utf8PathBuf;
use clap::{Args, Parser, Subcommand};
use given_when_then::scenario_run::ScenarioCase;
use given_when_then_report::{GoRetryHistory, RunnerExit, ScenarioFilters, read_run_report};

use compare::{CompareArguments, compare_saved_runs};
use gleam_run::{GleamArguments, rerun_gleam_case, run_gleam};
use odin_run::{OdinArguments, run_odin};
use report_opening::ReportOpening;
use report_run::{RunExit, RunOutcome, report_go_run, report_luau_run, run_and_report};
use run_refusal::RunRefusal;
use runner_invocation::{CargoRunner, RunnerInvocation};
use settings_file::read_run_settings;

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    /// Run the tests once and write the scenario report.
    #[command(name = "given-when-then")]
    GivenWhenThen {
        #[command(subcommand)]
        runner: RunnerCommand,
    },
}

#[derive(Subcommand)]
enum RunnerCommand {
    /// Run the tests with `cargo nextest run <ARGUMENTS>`.
    Nextest(RunArguments),
    /// Run the tests with `cargo test <ARGUMENTS>`; arguments after `--` go to the test binaries.
    Test(RunArguments),
    /// Run one or several Erlang-target Gleam projects and write their scenario report.
    Gleam(GleamArguments),
    /// Build and run Odin test packages and write their scenario report.
    Odin(OdinArguments),
    /// Run one case from a saved report with its original runner and build settings.
    Rerun(RerunArguments),
    /// Compare two saved runs and write a Changes report.
    Compare(CompareArguments),
    /// Write report.json and report.html from the Go test artifacts in `RUN_DIRECTORY` and open
    /// the page according to the workspace's settings.
    RenderGo {
        /// Require the retry history saved by an opt-in Go retry run.
        #[arg(long)]
        retry_history: bool,
        run_directory: Utf8PathBuf,
    },
    /// Write report.json and report.html from the files `oja-gwt test` saved in `RUN_DIRECTORY`,
    /// open the page when the project's settings ask, and exit as a run does.
    RenderLuau { run_directory: Utf8PathBuf },
    /// Read `given-when-then.toml` in `PROJECT`, exiting 2 when it is refused, so a test host can
    /// refuse bad settings before it runs anything.
    CheckSettings { project: Utf8PathBuf },
}

#[derive(Args)]
struct RunArguments {
    /// The directory that holds each run's directory [default: <target>/given-when-then].
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
    /// Require this scenario tag. Repeat to require several tags.
    #[arg(long = "tag", value_name = "TAG")]
    tags: Vec<String>,
    /// Require this exact behavior ID.
    #[arg(long = "behavior", value_name = "ID")]
    behaviors: Vec<String>,
    /// Require this exact Feature name.
    #[arg(long = "feature", value_name = "NAME")]
    features: Vec<String>,
    /// Native runner arguments. Put scenario filters before these arguments.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    arguments: Vec<String>,
}

#[derive(Args)]
struct RerunArguments {
    /// The saved report.json.
    #[arg(long)]
    from: Utf8PathBuf,
    /// A behavior ID, or behavior ID and example key separated by a slash.
    #[arg(long)]
    case: String,
}

fn rerun_case(run: &RerunArguments) -> Result<RunOutcome, RunRefusal> {
    let report = read_run_report(&run.from)?;
    let target = report.rerun_target(&run.case)?;
    if let given_when_then_report::TestRunner::Gleam = report.run.runner {
        return rerun_gleam_case(target);
    }
    let invocation = RunnerInvocation::rerun(
        CargoRunner::try_from(report.run.runner)?,
        report.run.rerun_arguments(&target.binary),
        report.run.manifest_replay(),
        target,
    )?;
    run_and_report(&invocation, None)
}

fn main() -> ExitCode {
    let command_line: Vec<_> = std::env::args_os().collect();
    let Cargo::GivenWhenThen { runner } = Cargo::parse_from(&command_line);
    match runner {
        RunnerCommand::Nextest(run) => {
            print_run(run_native(CargoRunner::Nextest, run, &command_line))
        }
        RunnerCommand::Test(run) => print_run(run_native(CargoRunner::Test, run, &command_line)),
        RunnerCommand::Gleam(run) => print_run(run_gleam(run)),
        RunnerCommand::Odin(run) => print_run(run_odin(run)),
        RunnerCommand::Rerun(run) => print_run(rerun_case(&run)),
        RunnerCommand::RenderGo {
            run_directory,
            retry_history: true,
        } => print_run(report_go_run(&run_directory, GoRetryHistory::Required)),
        RunnerCommand::RenderGo {
            run_directory,
            retry_history: false,
        } => print_run(report_go_run(&run_directory, GoRetryHistory::IfPresent)),
        RunnerCommand::RenderLuau { run_directory } => print_run(report_luau_run(&run_directory)),
        RunnerCommand::CheckSettings { project } => match read_run_settings(&project) {
            Ok(_) => ExitCode::SUCCESS,
            Err(refusal) => command_refused(&refusal),
        },
        RunnerCommand::Compare(arguments) => match compare_saved_runs(&arguments) {
            Ok(files) => {
                println!("{}", files.html);
                println!("{}", files.json);
                ExitCode::SUCCESS
            }
            Err(refusal) => command_refused(&refusal),
        },
    }
}

fn run_native(
    runner: CargoRunner,
    mut run: RunArguments,
    command_line: &[OsString],
) -> Result<RunOutcome, RunRefusal> {
    // Clap consumes a separator that starts the trailing runner arguments.
    if command_line
        .iter()
        .rev()
        .nth(run.arguments.len())
        .is_some_and(|word| word == "--")
    {
        run.arguments.insert(0, "--".to_owned());
    }
    let invocation = match ScenarioFilters::parse(run.tags, run.behaviors, run.features)? {
        Some(filters) => RunnerInvocation::filtered(runner, run.arguments, filters),
        None => match runner {
            CargoRunner::Test => RunnerInvocation::cargo_test(run.arguments),
            CargoRunner::Nextest => RunnerInvocation::nextest(run.arguments),
        },
    };
    run_and_report(&invocation, run.report_dir)
}

fn print_run(run: Result<RunOutcome, RunRefusal>) -> ExitCode {
    match run {
        Ok(outcome) => {
            println!("{}", outcome.verdict);
            println!("{}", outcome.html_report);
            match outcome.opening {
                ReportOpening::Failed { path, source } => {
                    eprintln!("cargo given-when-then: Cannot open {path}: {source}");
                }
                ReportOpening::NotAsked | ReportOpening::Opened => {}
            }
            match outcome.exit {
                RunExit::Reported => ExitCode::SUCCESS,
                RunExit::Native { exit, unread } => {
                    name_unread_cases(unread);
                    match exit {
                        RunnerExit::Code { code } => {
                            u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from)
                        }
                        RunnerExit::Signal { .. } => ExitCode::FAILURE,
                    }
                }
                RunExit::Incomplete { first, remaining } => {
                    name_unread_cases(std::iter::once(first).chain(remaining));
                    ExitCode::from(3)
                }
            }
        }
        Err(refusal) => command_refused(&refusal),
    }
}

/// Names each selected case that left no readable saved result.
fn name_unread_cases(cases: impl IntoIterator<Item = ScenarioCase<String>>) {
    for case in cases {
        eprintln!("Incomplete: {case} has no readable saved result");
    }
}

fn command_refused(refusal: &impl Display) -> ExitCode {
    eprintln!("cargo given-when-then: {refusal}");
    ExitCode::from(2)
}
