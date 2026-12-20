mod attempt_conversion;
mod attempt_records;
mod binary_digest;
mod build_run_input;
mod cargo_test_arguments;
mod cargo_test_listing;
mod case_outcome;
mod catalog_tests;
mod junit_output;
mod libtest_arguments;
mod matcher_catalog;
mod nextest_arguments;
mod nextest_listing;
mod nextest_tool_config;
mod report_run;
mod report_tool;
mod rerun_invocation;
mod run_directory;
mod run_input_wire;
mod run_provenance;
mod run_refusal;
mod runner_invocation;
mod rust_metadata;
mod saved_report_rerun;
mod scenario_execution;
mod scenario_filters;
mod source_revision;
mod step_conversion;
mod test_selection;
mod workspace_manifest;

use std::ffi::OsString;
use std::fmt::Display;
use std::process::ExitCode;

use camino::Utf8PathBuf;
use clap::{Args, Parser, Subcommand};

use report_run::{RuntimeTools, run_and_report};
use report_tool::{CompareRequest, ReportTool, check_settings, compare_reports};
use run_refusal::RunRefusal;
use runner_invocation::{CargoRunner, CargoTool, RunnerInvocation};
use saved_report_rerun::load_saved_rerun;
use scenario_filters::{RawFilterInput, ScenarioFilters};

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    #[command(name = "given-when-then")]
    GivenWhenThen {
        #[command(subcommand)]
        runner: RunnerCommand,
    },
}

#[derive(Subcommand)]
enum RunnerCommand {
    Nextest(RunArguments),
    Test(RunArguments),
    Rerun(RerunArguments),
    Compare(CompareArguments),
    CheckSettings { project: Utf8PathBuf },
}

#[derive(Args)]
struct RunArguments {
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
    #[arg(long = "tag", value_name = "TAG")]
    tags: Vec<String>,
    #[arg(long = "behavior", value_name = "ID")]
    behaviors: Vec<String>,
    #[arg(long = "feature", value_name = "NAME")]
    features: Vec<String>,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    arguments: Vec<String>,
}

#[derive(Args)]
struct RerunArguments {
    #[arg(long)]
    from: Utf8PathBuf,
    #[arg(long)]
    case: String,
}

#[derive(Args)]
struct CompareArguments {
    #[arg(long)]
    previous: Utf8PathBuf,
    #[arg(long)]
    current: Utf8PathBuf,
    #[arg(long)]
    report_dir: Option<Utf8PathBuf>,
}

fn main() -> ExitCode {
    let command_line: Vec<_> = std::env::args_os().collect();
    let Cargo::GivenWhenThen { runner } = Cargo::parse_from(&command_line);
    let cargo_tool = CargoTool::new(executable_from_env(ExecutableEnv {
        variable: "CARGO",
        default: "cargo",
    }));
    let report_tool = ReportTool::new(executable_from_env(ExecutableEnv {
        variable: "GWT_REPORT_BIN",
        default: "gwt-report",
    }));
    let tools = RuntimeTools {
        cargo: &cargo_tool,
        report: &report_tool,
    };
    let outcome = match runner {
        RunnerCommand::Nextest(run) => run_native(tools, CargoRunner::Nextest, run, &command_line),
        RunnerCommand::Test(run) => run_native(tools, CargoRunner::Test, run, &command_line),
        RunnerCommand::Rerun(run) => rerun_case(tools, &run),
        RunnerCommand::Compare(arguments) => {
            let request = CompareRequest {
                previous: arguments.previous,
                current: arguments.current,
                report_dir: arguments.report_dir,
            };
            compare_reports(&report_tool, &request).map_err(RunRefusal::from)
        }
        RunnerCommand::CheckSettings { project } => {
            check_settings(&report_tool, &project).map_err(RunRefusal::from)
        }
    };
    match outcome {
        Ok(exit_code) => exit_code,
        Err(refusal) => command_refused(&refusal),
    }
}

#[derive(Clone, Copy)]
struct ExecutableEnv<'name> {
    variable: &'name str,
    default: &'name str,
}

fn executable_from_env(spec: ExecutableEnv<'_>) -> OsString {
    match std::env::var_os(spec.variable) {
        Some(value) if !value.is_empty() => value,
        Some(_) | None => OsString::from(spec.default),
    }
}

fn rerun_case(tools: RuntimeTools<'_>, run: &RerunArguments) -> Result<ExitCode, RunRefusal> {
    let resolved = load_saved_rerun(&run.from, &run.case)?;
    let invocation = RunnerInvocation::rerun(
        CargoRunner::from(resolved.runner_kind),
        &resolved.saved_arguments,
        &resolved.metadata.manifest,
        resolved.target,
    )?;
    run_and_report(tools, &invocation, None)
}

fn run_native(
    tools: RuntimeTools<'_>,
    runner: CargoRunner,
    mut run: RunArguments,
    command_line: &[OsString],
) -> Result<ExitCode, RunRefusal> {
    if command_line
        .iter()
        .rev()
        .nth(run.arguments.len())
        .is_some_and(|word| word == "--")
    {
        run.arguments.insert(0, "--".to_owned());
    }
    let filters = ScenarioFilters::parse(RawFilterInput {
        tags: run.tags,
        behaviors: run.behaviors,
        features: run.features,
    })?;
    let invocation = match filters {
        Some(filters) => RunnerInvocation::filtered(runner, run.arguments, filters),
        None => match runner {
            CargoRunner::Test => RunnerInvocation::cargo_test(run.arguments),
            CargoRunner::Nextest => RunnerInvocation::nextest(run.arguments),
        },
    };
    run_and_report(tools, &invocation, run.report_dir)
}

fn command_refused(refusal: &impl Display) -> ExitCode {
    eprintln!("cargo given-when-then: {refusal}");
    ExitCode::from(2)
}
