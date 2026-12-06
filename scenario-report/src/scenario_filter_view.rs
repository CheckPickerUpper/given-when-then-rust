//! Displays the actual commands and outcomes for target-specific Cargo runs.

use super::report_text::{ShellWordRefusal, runner_exit_text, shell_command_line};
use super::run_facts::{CargoTargetExecution, CargoTargetOutcome, TestRunner};

impl CargoTargetExecution {
    pub(super) fn command_line(&self) -> Result<String, ShellWordRefusal> {
        shell_command_line(
            TestRunner::CargoTest
                .command()
                .iter()
                .copied()
                .chain(self.arguments.iter().map(String::as_str)),
        )
    }

    pub(super) fn exit_text(&self) -> String {
        match &self.outcome {
            CargoTargetOutcome::Exited { exit } => runner_exit_text(exit),
            CargoTargetOutcome::CouldNotStart { source } => format!("Could not start: {source}"),
        }
    }
}
