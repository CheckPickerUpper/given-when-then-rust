//! Rerunning a case from a copy of a saved report.

// Clippy's allow-*-in-tests covers #[cfg(test)] code and does not count a workspace member's tests/ folder (rust-clippy#13981).
#![cfg(test)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptOutcome, ScenarioCase};
use given_when_then_report::{LocatedCaseKind, RunReport, SavedAttempt, read_run_report};

#[test]
fn reruns_only_the_selected_case_from_a_relocated_report() {
    let scratch = std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let scratch = std::path::absolute(scratch).expect("The scratch path can be made absolute");
    let relocated = tempfile::tempdir_in(&scratch).expect("The copied report has a directory");
    let relocated_report = Utf8Path::from_path(relocated.path())
        .expect("The copied report directory has a UTF-8 path")
        .join("report.json");
    let behavior = "checkout.member_discount";
    let sibling_example = "standard_order";
    let selected_case = ScenarioCase::from(ScenarioCase::Example {
        behavior,
        key: "large_order",
    });
    let sibling_case = ScenarioCase::from(ScenarioCase::Example {
        behavior,
        key: sibling_example,
    });
    let case_key = selected_case.to_string();

    for runner in ["test", "nextest"] {
        let original = tempfile::tempdir_in(&scratch).expect("The original report has a directory");
        let original_directory = Utf8Path::from_path(original.path())
            .expect("The original report directory has a UTF-8 path");
        let original_report = run_report_command(&[
            runner,
            "--report-dir",
            original_directory.as_str(),
            "--locked",
            "--package",
            "given-when-then",
            "--test",
            "checkout_scenarios",
            "--",
            sibling_example,
        ]);
        let original_run =
            read_run_report(&original_report).expect("The original report is readable");
        assert_eq!(only_saved_attempt(&original_run).record.case, sibling_case);

        fs::copy(&original_report, &relocated_report).expect("The saved report can be copied");
        original.close().expect("The original run can be removed");

        let rerun_report = run_report_command(&[
            "rerun",
            "--from",
            relocated_report.as_str(),
            "--case",
            &case_key,
        ]);
        let rerun = read_run_report(&rerun_report).expect("The rerun report is readable");
        assert_eq!(rerun.run.runner.command().get(1), Some(&runner));
        assert!(
            rerun
                .run
                .arguments
                .iter()
                .any(|argument| argument == "--locked")
        );

        let attempt = only_saved_attempt(&rerun);
        assert_eq!(attempt.record.case, selected_case);
        assert_eq!(attempt.record.outcome, AttemptOutcome::Passed);
    }
}

fn run_report_command(arguments: &[&str]) -> Utf8PathBuf {
    // Cargo runs integration tests from the package and forwards the subcommand name to the binary.
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-given-when-then"))
        .current_dir("..")
        .arg("given-when-then")
        .args(arguments)
        .output()
        .expect("The report command can start");
    assert!(
        output.status.success(),
        "cargo given-when-then {arguments:?} exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = std::str::from_utf8(&output.stdout).expect("The command prints UTF-8");
    let html_report = stdout
        .lines()
        .last()
        .expect("The command prints the report path");
    Utf8Path::new(html_report).with_extension("json")
}

fn only_saved_attempt(report: &RunReport) -> &SavedAttempt {
    let [attempt] = report
        .located_cases()
        .into_iter()
        .flat_map(|located| match located.case {
            LocatedCaseKind::Written { case, .. } => case.report_case().outcome.saved_attempts(),
            LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => Vec::new(),
        })
        .chain(&report.unmatched_attempts)
        .collect::<Vec<_>>()
        .try_into()
        .expect("The report contains exactly one saved attempt");
    attempt
}
