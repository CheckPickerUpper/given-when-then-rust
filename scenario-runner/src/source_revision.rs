//! The commit a run built and the paths changed since it, read from Git.

use std::process::Command;

use camino::Utf8Path;
use given_when_then_report::{GitReadFailure, WorktreeStatus};

use crate::run_refusal::{command_line, runner_exit};

pub(crate) struct CheckoutReadings {
    pub(crate) commit: Result<String, GitReadFailure>,
    pub(crate) worktree: Result<WorktreeStatus, GitReadFailure>,
}

/// Reads HEAD and worktree status independently so a failed command preserves the other reading.
pub(crate) fn read_checkout(workspace_root: &Utf8Path) -> CheckoutReadings {
    let mut head = git(workspace_root, &["rev-parse", "HEAD"]);
    let commit = read_git(&mut head).map(|output| output.trim().to_owned());
    let mut status = git(
        workspace_root,
        &["-c", "core.quotePath=true", "status", "--porcelain=v1"],
    );
    let worktree = read_git(&mut status).map(|output| WorktreeStatus {
        entries: output.lines().map(str::to_owned).collect(),
    });
    CheckoutReadings { commit, worktree }
}

fn git(workspace_root: &Utf8Path, arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.current_dir(workspace_root).args(arguments);
    command
}

fn read_git(command: &mut Command) -> Result<String, GitReadFailure> {
    let output = command.output().map_err(|source| GitReadFailure::Spawn {
        command: command_line(command),
        source: source.into(),
    })?;
    if !output.status.success() {
        return Err(GitReadFailure::Exit {
            command: command_line(command),
            exit: runner_exit(output.status),
            stdout: output.stdout,
            stderr: output.stderr,
        });
    }
    String::from_utf8(output.stdout).map_err(|source| {
        let invalid = source.utf8_error();
        GitReadFailure::NotUtf8 {
            command: command_line(command),
            stdout: source.into_bytes(),
            valid_up_to: invalid.valid_up_to(),
            invalid_byte_count: invalid.error_len(),
        }
    })
}
