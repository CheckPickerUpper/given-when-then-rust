mod attempt_conversion;
mod attempt_records;
mod binary_digest;
mod build_report;
mod cargo_test_arguments;
mod cargo_test_listing;
mod case_outcome;
mod catalog_tests;
mod compare_runs;
mod comparison_types;
mod junit_output;
mod libtest_arguments;
mod matcher_catalog;
mod nextest_arguments;
mod nextest_listing;
mod nextest_tool_config;
mod provenance_wire;
mod report_opening;
mod report_queries;
mod report_render;
mod report_run;
mod report_shell;
mod report_text;
mod report_wire;
mod rerun_invocation;
mod run_directory;
mod run_provenance;
mod run_refusal;
mod runner_invocation;
mod rust_metadata;
mod saved_report_read;
mod saved_report_rerun;
mod scenario_execution;
mod scenario_filters;
mod settings_file;
mod source_frame;
mod source_revision;
mod step_conversion;
mod test_selection;
mod workspace_manifest;

use std::ffi::OsString;
use std::fmt::Display;
use std::process::ExitCode;

use camino::Utf8PathBuf;
use clap::{Args, Parser, Subcommand};
use jiff::Timestamp;

use compare_runs::{CompareRequest, compare_saved_runs};
use report_run::run_and_report;
use run_refusal::RunRefusal;
use runner_invocation::{CargoTool, RunnerInvocation};
use rust_metadata::CargoRunner;
use saved_report_rerun::load_saved_rerun;
use scenario_filters::{RawFilterInput, ScenarioFilters};
use settings_file::{format_settings_plain, read_project_settings};

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    #[command(
        name = "given-when-then",
        version,
        about = "Run Rust Given/When/Then scenarios and write standalone HTML reports"
    )]
    GivenWhenThen {
        #[command(subcommand)]
        runner: RunnerCommand,
    },
}

#[derive(Subcommand)]
enum RunnerCommand {
    #[command(about = "Run scenarios with cargo nextest and write a report")]
    Nextest(RunArguments),
    #[command(about = "Run scenarios with cargo test and write a report")]
    Test(RunArguments),
    #[command(about = "Rerun one case from a saved report.json")]
    Rerun(RerunArguments),
    #[command(about = "Compare two saved report.json files and write a changes report")]
    Compare(CompareArguments),
    #[command(about = "Validate given-when-then.toml settings for a project")]
    CheckSettings(CheckSettingsArguments),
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

#[derive(Args)]
struct CheckSettingsArguments {
    #[arg(long)]
    json: bool,
    project: Utf8PathBuf,
}

fn main() -> ExitCode {
    let command_line: Vec<_> = std::env::args_os().collect();
    let Cargo::GivenWhenThen { runner } = Cargo::parse_from(&command_line);
    let cargo_tool = CargoTool::new(executable_from_env(ExecutableEnv {
        variable: "CARGO",
        default: "cargo",
    }));
    let outcome = match runner {
        RunnerCommand::Nextest(run) => {
            run_native(&cargo_tool, CargoRunner::Nextest, run, &command_line)
        }
        RunnerCommand::Test(run) => run_native(&cargo_tool, CargoRunner::Test, run, &command_line),
        RunnerCommand::Rerun(run) => rerun_case(&cargo_tool, &run),
        RunnerCommand::Compare(arguments) => run_compare(arguments),
        RunnerCommand::CheckSettings(arguments) => run_check_settings(&arguments),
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

fn rerun_case(cargo: &CargoTool, run: &RerunArguments) -> Result<ExitCode, RunRefusal> {
    let resolved = load_saved_rerun(&run.from, &run.case)?;
    let invocation = RunnerInvocation::rerun(
        resolved.runner_kind,
        &resolved.saved_arguments,
        &resolved.manifest,
        resolved.target,
    )?;
    run_and_report(cargo, &invocation, None)
}

fn run_native(
    cargo: &CargoTool,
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
    run_and_report(cargo, &invocation, run.report_dir)
}

fn run_compare(arguments: CompareArguments) -> Result<ExitCode, RunRefusal> {
    let request = CompareRequest {
        previous: arguments.previous,
        current: arguments.current,
        report_dir: arguments.report_dir,
    };
    let files = compare_saved_runs(&request, Timestamp::now())?;
    println!("{}", files.html);
    println!("{}", files.json);
    Ok(ExitCode::SUCCESS)
}

fn run_check_settings(arguments: &CheckSettingsArguments) -> Result<ExitCode, RunRefusal> {
    let settings = read_project_settings(&arguments.project)?;
    if arguments.json {
        let encoded = serde_json::to_string(&settings).map_err(RunRefusal::EncodeSettings)?;
        println!("{encoded}");
    } else {
        println!("{}", format_settings_plain(&settings));
    }
    Ok(ExitCode::SUCCESS)
}

fn command_refused(refusal: &impl Display) -> ExitCode {
    eprintln!("cargo given-when-then: {refusal}");
    ExitCode::from(2)
}
