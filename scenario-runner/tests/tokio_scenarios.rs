//! Saved outcomes and source frames for asynchronous scenarios in both native runners.

// Clippy's allow-*-in-tests covers #[cfg(test)] code in a workspace member (rust-clippy#13981).
#![cfg(test)]

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::panic_location::{PanicLocation, SourcePosition, StepCallSite};
use given_when_then::scenario_catalog::AdditionalStepLabel;
use given_when_then::scenario_run::{
    AttemptOutcome, PanicStep, PhaseOccurrence, RecordedStep, RecordedStepPosition, StepPhase,
};
use given_when_then_report::{
    FramedPoint, FramedPosition, LocatedCaseKind, RunReport, SavedAttempt, read_run_report,
};
use nextest_metadata::NextestExitCode;

const SCENARIOS_PATH: &str = "tests/tokio_scenarios.rs";
const SCENARIOS: &str = include_str!("fixtures/tokio_scenarios.rs");

#[test]
fn tokio_scenarios_keep_outcomes_and_the_step_that_called_a_failing_async_helper() {
    let scratch = std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let project = tempfile::tempdir_in(scratch).expect("The fixture project has a directory");
    let project_path = Utf8PathBuf::try_from(
        std::path::absolute(project.path()).expect("The project path can be made absolute"),
    )
    .expect("The project path is UTF-8");
    write_project(&project_path);
    let report_directory = project_path.join("reports");

    for (runner, failed_test_exit) in [("test", 101), ("nextest", NextestExitCode::TEST_RUN_FAILED)]
    {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-given-when-then"))
            .current_dir(&project_path)
            .args([
                "given-when-then",
                runner,
                "--report-dir",
                report_directory.as_str(),
                "--features",
                "tokio",
                "--test",
                "tokio_scenarios",
            ])
            .output()
            .expect("The given-when-then command can start");
        let stdout = std::str::from_utf8(&output.stdout).expect("The command prints UTF-8");
        assert_eq!(
            output.status.code(),
            Some(failed_test_exit),
            "cargo given-when-then {runner} exits with its native failure status\nstdout:\n{stdout}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stderr),
        );
        let report_path = Utf8Path::new(
            stdout
                .lines()
                .last()
                .expect("The command prints the report path"),
        );
        let report = read_run_report(&report_path.with_extension("json"))
            .expect("The JSON report is readable");
        let html = fs::read_to_string(report_path).expect("The HTML report is readable");
        assert_async_outcomes(&report, &html);
    }
}

fn write_project(path: &Utf8Path) {
    let repository = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("The runner package is in the repository");
    let dependency_path = toml::Value::String(repository.as_str().to_owned());
    // The two failures run in an independent consumer so the workspace suite can pass.
    let manifest = format!(
        r#"[package]
name = "async-scenario-consumer"
version = "0.0.0"
edition = "2024"

[workspace]

[[test]]
name = "tokio_scenarios"
path = "{SCENARIOS_PATH}"

[features]
tokio = ["gwt/tokio", "dep:tokio"]

[dependencies]
gwt = {{ package = "given-when-then", path = {dependency_path} }}
serde = {{ version = "1", features = ["derive"] }}
tokio = {{ version = "1", optional = true, default-features = false }}
"#,
    );
    fs::create_dir(path.join("tests")).expect("The fixture has a tests directory");
    fs::write(path.join("Cargo.toml"), manifest).expect("The fixture manifest is writable");
    fs::copy(repository.join("Cargo.lock"), path.join("Cargo.lock"))
        .expect("The fixture starts from the workspace's locked dependency versions");
    fs::write(path.join(SCENARIOS_PATH), SCENARIOS).expect("The fixture scenarios are writable");
}

fn assert_async_outcomes(report: &RunReport, html: &str) {
    assert!(report.read_issues.is_empty());
    assert!(report.unmatched_attempts.is_empty());
    let mut attempts = BTreeMap::new();
    for located in report.located_cases() {
        let LocatedCaseKind::Written { case, .. } = located.case else {
            panic!("Every async scenario in the fixture is written");
        };
        let [attempt]: [&SavedAttempt; 1] = case
            .report_case()
            .outcome
            .saved_attempts()
            .try_into()
            .expect("Each scenario case saves exactly one attempt");
        assert!(attempt.record.duration > Duration::ZERO);
        assert!(
            attempts
                .insert(attempt.record.case.to_string(), &attempt.record.outcome)
                .is_none()
        );
    }
    assert_eq!(attempts.len(), 4);
    assert!(matches!(
        attempts.get("balance.lookup/checking"),
        Some(AttemptOutcome::Passed)
    ));
    assert!(matches!(
        attempts.get("balance.bonus"),
        Some(AttemptOutcome::NotYetProven(_))
    ));
    assert!(matches!(
        attempts.get("balance.interest"),
        Some(AttemptOutcome::UnexpectedPass(_))
    ));
    assert!(html.contains("Not yet proven"));
    assert!(html.contains("Unexpected pass"));

    let Some(AttemptOutcome::Panicked(panic)) = attempts.get("balance.cache") else {
        panic!("The failed async expectation is recorded as a panic");
    };
    assert_eq!(
        panic.step,
        PanicStep::InStep(RecordedStep {
            phase: StepPhase::Then,
            occurrence: PhaseOccurrence::FIRST,
            position: RecordedStepPosition::Additional {
                ordinal: NonZeroUsize::MIN,
                label: AdditionalStepLabel::But,
            },
        })
    );
    let PanicLocation::At {
        position: FramedPosition::Point(FramedPoint { position, .. }),
        call_site:
            StepCallSite::Called(FramedPosition::Point(FramedPoint {
                position: caller, ..
            })),
    } = &panic.location
    else {
        panic!(
            "The report locates the assertion and the step that awaited the helper with exact columns: {:?}",
            panic.location
        );
    };
    assert_eq!(
        *position,
        fixture_position("expect(balance).to_equal(75);", "to_equal")
    );
    assert_eq!(
        *caller,
        fixture_position(
            r#"but!("The cached balance matches the ledger", |check| { check_balance(balance).await; });"#,
            "await;"
        )
    );
    assert!(html.contains("The cached balance matches the ledger"));
    for location in [position.to_string(), format!("Called from {caller}")] {
        let (_, source) = html
            .split_once(&format!("<code>{location}</code>"))
            .expect("The report shows the exact source location");
        let (frame, _) = source
            .split_once("</pre>")
            .expect("The source location has a code frame");
        assert!(frame.contains("class=\"giallo-caret-target\""));
    }
}

fn fixture_position(statement: &str, token: &str) -> SourcePosition {
    let (line_index, line) = SCENARIOS
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == statement)
        .expect("The fixture contains the expected source line");
    let column_index = line
        .find(token)
        .expect("The source line contains the expected token");
    SourcePosition {
        file: SCENARIOS_PATH.into(),
        line: u32::try_from(line_index + 1).expect("The fixture line number fits in u32"),
        column: u32::try_from(column_index + 1).expect("The fixture column fits in u32"),
    }
}
