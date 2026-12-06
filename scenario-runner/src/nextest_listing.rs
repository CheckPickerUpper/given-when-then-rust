//! The test binaries and selection that `cargo nextest list` reports.

use std::ffi::OsStr;
use std::process::Command;

use camino::Utf8Path;
use given_when_then_report::{TestSelection, catalog_tests};

use crate::nextest_tool_config::tool_config_arguments;
use crate::run_refusal::{CommandRefusal, RunRefusal, captured_output, command_line};
use crate::runner_invocation::{ListedBinary, cargo};

/// Builds the tests and reads nextest's list of every binary with the run's filters.
///
/// Each binary's catalog tests come from its own ignored-test list, because nextest
/// lists no tests for a binary its filter skipped and that binary still has a catalog.
/// It reads the run's tool config, as the run does, so both see the same nextest settings.
pub(crate) fn list_nextest_binaries(
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    tool_config: &Utf8Path,
) -> Result<Vec<ListedBinary>, RunRefusal> {
    let mut list = nextest_list_command(arguments, tool_config);
    let output = captured_output(&mut list).map_err(|refusal| match refusal {
        CommandRefusal::CommandFailed(failure) if failure.status.code() == Some(2) => {
            RunRefusal::NextestListUsage(failure)
        }
        refusal @ (CommandRefusal::Spawn { .. }
        | CommandRefusal::CommandFailed(_)
        | CommandRefusal::OutputNotUtf8 { .. }) => RunRefusal::Command(refusal),
    })?;
    let binaries =
        TestSelection::from_nextest(output.as_bytes()).map_err(|source| RunRefusal::TestList {
            command: command_line(&list),
            source,
        })?;
    binaries
        .into_iter()
        .map(|binary| {
            let mut ignored = Command::new(&binary.path);
            ignored
                .current_dir(&binary.cwd)
                .args(["--list", "--ignored"]);
            let listing = captured_output(&mut ignored)?;
            let catalog_tests = catalog_tests(&listing).map_err(|source| RunRefusal::TestList {
                command: command_line(&ignored),
                source,
            })?;
            Ok(ListedBinary {
                id: binary.id,
                path: binary.path,
                cwd: binary.cwd,
                selection: binary.selection,
                catalog_tests,
            })
        })
        .collect()
}

fn nextest_list_command(
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    tool_config: &Utf8Path,
) -> Command {
    let mut list = cargo();
    list.args(["nextest", "list", "--message-format", "json"])
        .args(tool_config_arguments(tool_config))
        .args(arguments);
    list
}

#[cfg(test)]
mod tests {
    use camino::Utf8Path;

    use super::{list_nextest_binaries, nextest_list_command};

    const HINT: &str =
        "This command passes its arguments to `cargo nextest list` as well as `cargo nextest run`";

    #[test]
    fn nextest_listing_keeps_run_only_options_out_of_its_arguments() {
        let command = nextest_list_command(
            ["--package".to_owned(), "checkout".to_owned()],
            Utf8Path::new("run/nextest-tool-config.toml"),
        );
        assert!(
            command
                .get_args()
                .all(|argument| argument != "--no-fail-fast")
        );
    }

    #[test]
    fn a_run_only_option_keeps_nextests_refusal_and_explains_profiles() {
        let refusal = list_nextest_binaries(
            ["--no-fail-fast".to_owned()],
            Utf8Path::new("unused-nextest-tool-config.toml"),
        )
        .err()
        .expect("nextest list refuses a run-only option");
        let message = refusal.to_string();
        assert!(message.contains("unexpected argument '--no-fail-fast'"));
        assert!(message.contains("exit status: 2"));
        assert!(message.contains(HINT));
    }

    #[test]
    fn a_build_failure_keeps_nextests_refusal_without_usage_advice() {
        let tool_config = camino::absolute_utf8(".scratch/unused-nextest-tool-config.toml")
            .expect("the test has a current directory");
        let refusal = list_nextest_binaries(
            [
                "--manifest-path".to_owned(),
                ".scratch/missing/Cargo.toml".to_owned(),
            ],
            &tool_config,
        )
        .err()
        .expect("the manifest cannot be read");
        let message = refusal.to_string();
        assert!(message.contains("manifest path `.scratch/missing/Cargo.toml` does not exist"));
        assert!(message.contains("exit status: 102"));
        assert!(!message.contains(HINT));
    }
}
