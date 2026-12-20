#![cfg(test)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;

#[derive(Deserialize)]
struct SavedReport {
    schema_version: u32,
    run: SavedReportRun,
    features: Vec<SavedFeature>,
}

#[derive(Deserialize)]
struct SavedReportRun {
    runner: SavedRunnerInfo,
    #[serde(default)]
    notes: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct SavedRunnerInfo {
    command: Vec<String>,
    #[serde(default)]
    arguments: Vec<String>,
}

#[derive(Deserialize)]
struct SavedFeature {
    sections: Vec<SavedFeatureSection>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedFeatureSection {
    Scenario { scenario: SavedScenario },
    Rule { scenarios: Vec<SavedScenario> },
}

#[derive(Deserialize)]
struct SavedScenario {
    behavior: String,
    body: SavedScenarioBody,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedScenarioBody {
    ToDo,
    Cases(SavedScenarioCases),
}

#[derive(Deserialize)]
struct SavedScenarioCases {
    cases: SavedCaseSet,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCaseSet {
    Single { case: SavedReportCase },
    Examples { rows: Vec<SavedExampleCase> },
}

#[derive(Deserialize)]
struct SavedExampleCase {
    key: String,
    case: SavedReportCase,
}

#[derive(Deserialize)]
struct SavedReportCase {
    outcome: SavedCaseOutcome,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCaseOutcome {
    NotRun {},
    Ran { attempts: SavedAttemptSequence },
    Incomplete { earlier_attempts: Vec<SavedAttempt> },
}

#[derive(Deserialize)]
struct SavedAttemptSequence {
    #[serde(default)]
    earlier: Vec<SavedAttempt>,
    latest: SavedAttempt,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
struct SavedAttempt {
    result: SavedAttemptResult,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedAttemptResult {
    Passed,
    NotYetProven {},
    UnexpectedPass {},
    Failed {},
}

struct RecordedCaseAttempt<'report> {
    case_address: String,
    attempt: &'report SavedAttempt,
}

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
    let selected_case = format!("{behavior}/large_order");
    let sibling_case = format!("{behavior}/{sibling_example}");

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
        let original_run = read_saved_report(&original_report);
        assert_eq!(original_run.schema_version, 1);
        assert_eq!(original_run.run.notes, Vec::<serde_json::Value>::new());
        assert_eq!(only_saved_attempt(&original_run).case_address, sibling_case);

        fs::copy(&original_report, &relocated_report).expect("The saved report can be copied");
        original.close().expect("The original run can be removed");

        let rerun_report = run_report_command(&[
            "rerun",
            "--from",
            relocated_report.as_str(),
            "--case",
            &selected_case,
        ]);
        let rerun = read_saved_report(&rerun_report);
        assert_eq!(rerun.schema_version, 1);
        assert_eq!(rerun.run.notes, Vec::<serde_json::Value>::new());
        assert_eq!(
            rerun.run.runner.command.get(1).map(String::as_str),
            Some(runner)
        );
        assert!(
            rerun
                .run
                .runner
                .arguments
                .iter()
                .any(|argument| argument == "--locked")
        );

        let recorded = only_saved_attempt(&rerun);
        assert_eq!(recorded.case_address, selected_case);
        assert_eq!(recorded.attempt.result, SavedAttemptResult::Passed);
    }
}

fn read_saved_report(path: &Utf8Path) -> SavedReport {
    let bytes = fs::read(path).expect("The saved report can be read");
    serde_json::from_slice(&bytes).expect("The saved report decodes as schema version 1 JSON")
}

fn run_report_command(arguments: &[&str]) -> Utf8PathBuf {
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

fn only_saved_attempt(report: &SavedReport) -> RecordedCaseAttempt<'_> {
    let mut recorded = Vec::new();
    for feature in &report.features {
        for section in &feature.sections {
            let scenarios = match section {
                SavedFeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
                SavedFeatureSection::Rule { scenarios } => scenarios.as_slice(),
            };
            for scenario in scenarios {
                collect_case_attempts(scenario, &mut recorded);
            }
        }
    }
    let [attempt] = recorded.try_into().unwrap_or_else(|items: Vec<_>| {
        panic!("Expected exactly one saved attempt, found {}", items.len())
    });
    attempt
}

fn collect_case_attempts<'report>(
    scenario: &'report SavedScenario,
    recorded: &mut Vec<RecordedCaseAttempt<'report>>,
) {
    let SavedScenarioBody::Cases(written) = &scenario.body else {
        return;
    };
    match &written.cases {
        SavedCaseSet::Single { case } => {
            push_outcome_attempts(&scenario.behavior, &case.outcome, recorded);
        }
        SavedCaseSet::Examples { rows } => {
            for row in rows {
                let address = format!("{}/{}", scenario.behavior, row.key);
                push_outcome_attempts(&address, &row.case.outcome, recorded);
            }
        }
    }
}

fn push_outcome_attempts<'report>(
    address: &str,
    outcome: &'report SavedCaseOutcome,
    recorded: &mut Vec<RecordedCaseAttempt<'report>>,
) {
    match outcome {
        SavedCaseOutcome::NotRun {} => {}
        SavedCaseOutcome::Ran { attempts } => {
            for attempt in attempts
                .earlier
                .iter()
                .chain(std::iter::once(&attempts.latest))
            {
                recorded.push(RecordedCaseAttempt {
                    case_address: address.to_owned(),
                    attempt,
                });
            }
        }
        SavedCaseOutcome::Incomplete { earlier_attempts } => {
            for attempt in earlier_attempts {
                recorded.push(RecordedCaseAttempt {
                    case_address: address.to_owned(),
                    attempt,
                });
            }
        }
    }
}
