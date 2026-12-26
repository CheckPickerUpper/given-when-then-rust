#![cfg(test)]

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::AdditionalStepLabel;
use given_when_then::scenario_run::StepPhase;
use nextest_metadata::NextestExitCode;
use serde::Deserialize;

const SCENARIOS_PATH: &str = "tests/tokio_scenarios.rs";
const SCENARIOS: &str = include_str!("fixtures/tokio_scenarios.rs");

#[derive(Deserialize)]
struct SavedReport {
    schema_version: u32,
    run: SavedReportRun,
    features: Vec<SavedFeature>,
}

#[derive(Deserialize)]
struct SavedReportRun {
    #[serde(default)]
    notes: Vec<serde_json::Value>,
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
    Incomplete {},
}

#[derive(Deserialize)]
struct SavedAttemptSequence {
    #[serde(default)]
    earlier: Vec<SavedAttempt>,
    latest: SavedAttempt,
}

#[derive(Deserialize)]
struct SavedAttempt {
    completed_at: Option<String>,
    result: SavedAttemptResult,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedAttemptResult {
    Passed,
    NotYetProven {},
    UnexpectedPass {},
    Failed { failure: SavedAttemptFailure },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedAttemptFailure {
    Assertions {
        step: SavedStepRef,
        assertions: Vec<SavedAssertionFailure>,
    },
    Panic {},
    Interrupted {},
    UnknownStep {},
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedStepRef {
    Primary {
        phase: StepPhase,
    },
    Additional {
        phase: StepPhase,
        ordinal: usize,
        label: AdditionalStepLabel,
    },
}

#[derive(Debug, Deserialize)]
struct SavedAssertionFailure {
    position: Option<SavedFramedPosition>,
    call_site: SavedCallSite,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCallSite {
    InStep,
    Called { position: SavedFramedPosition },
    NotFound {},
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
struct SavedSourcePosition {
    file: Utf8PathBuf,
    line: usize,
    column: Option<usize>,
}

impl fmt::Display for SavedSourcePosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.column {
            Some(column) => write!(formatter, "{}:{}:{column}", self.file, self.line),
            None => write!(formatter, "{}:{}", self.file, self.line),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SavedFramedPosition {
    #[serde(flatten)]
    position: SavedSourcePosition,
    frame: SavedCodeFrame,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedCodeFrame {
    Read {
        first_line: usize,
        lines: Vec<String>,
    },
    Unreadable {},
    LineOutsideFile {},
}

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
        let bytes =
            fs::read(report_path.with_extension("json")).expect("The JSON report is readable");
        let report: SavedReport =
            serde_json::from_slice(&bytes).expect("The JSON report decodes as schema version 1");
        let html = fs::read_to_string(report_path).expect("The HTML report is readable");
        assert_async_outcomes(&report, &html);
    }
}

fn write_project(path: &Utf8Path) {
    let repository = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("The runner package is in the repository");
    let dependency_path = serde_json::to_string(repository.as_str())
        .expect("The repository path encodes as a TOML string");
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

fn assert_async_outcomes(report: &SavedReport, html: &str) {
    assert_eq!(report.schema_version, 1);
    assert_eq!(report.run.notes, Vec::<serde_json::Value>::new());
    let mut attempts = BTreeMap::new();
    for feature in &report.features {
        for section in &feature.sections {
            let scenarios = match section {
                SavedFeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
                SavedFeatureSection::Rule { scenarios } => scenarios.as_slice(),
            };
            for scenario in scenarios {
                let SavedScenarioBody::Cases(written) = &scenario.body else {
                    panic!("Every async scenario in the fixture is written");
                };
                match &written.cases {
                    SavedCaseSet::Single { case } => {
                        record_single_attempt(&scenario.behavior, case, &mut attempts);
                    }
                    SavedCaseSet::Examples { rows } => {
                        for row in rows {
                            let address = format!("{}/{}", scenario.behavior, row.key);
                            record_single_attempt(&address, &row.case, &mut attempts);
                        }
                    }
                }
            }
        }
    }
    assert_eq!(attempts.len(), 4);
    assert!(matches!(
        attempts.get("balance.lookup/checking"),
        Some(SavedAttemptResult::Passed)
    ));
    assert!(matches!(
        attempts.get("balance.bonus"),
        Some(SavedAttemptResult::NotYetProven {})
    ));
    assert!(matches!(
        attempts.get("balance.interest"),
        Some(SavedAttemptResult::UnexpectedPass {})
    ));
    let embedded_json = extract_embedded_report_json(html);
    let embedded_report: SavedReport = serde_json::from_str(embedded_json)
        .expect("The HTML report embeds valid schema version 1 report JSON");
    assert_eq!(embedded_report.schema_version, 1);
    assert!(embedded_json.contains("balance.bonus"));
    assert!(embedded_json.contains("balance.interest"));
    assert_failed_cache_case(attempts.get("balance.cache").copied(), embedded_json);
}

fn extract_embedded_report_json(html: &str) -> &str {
    let marker = r#"<script id="gwt-report-data" type="application/json">"#;
    let (_, after_open) = html
        .split_once(marker)
        .expect("The HTML report includes the embedded report JSON script");
    let (payload, _) = after_open
        .split_once("</script>")
        .expect("The embedded report JSON script closes cleanly");
    payload
}

fn assert_failed_cache_case(cache_result: Option<&SavedAttemptResult>, embedded_json: &str) {
    let Some(SavedAttemptResult::Failed {
        failure: SavedAttemptFailure::Assertions { step, assertions },
    }) = cache_result
    else {
        panic!(
            "The failed async expectation is recorded as an assertion failure: {cache_result:?}"
        );
    };
    assert_eq!(
        *step,
        SavedStepRef::Additional {
            phase: StepPhase::Then,
            ordinal: 1,
            label: AdditionalStepLabel::But,
        }
    );
    let [assertion] = assertions.as_slice() else {
        panic!("Expected one failing assertion, found {assertions:?}");
    };
    let (
        Some(SavedFramedPosition {
            position,
            frame:
                SavedCodeFrame::Read {
                    first_line: assertion_first_line,
                    lines: assertion_lines,
                },
        }),
        SavedCallSite::Called {
            position:
                SavedFramedPosition {
                    position: caller,
                    frame:
                        SavedCodeFrame::Read {
                            first_line: caller_first_line,
                            lines: caller_lines,
                        },
                },
        },
    ) = (&assertion.position, &assertion.call_site)
    else {
        panic!(
            "The report locates the assertion and the step that awaited the helper with exact columns: {assertion:?}"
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
    assert_eq!(
        assertion_lines
            .get(position.line - *assertion_first_line)
            .map(|line| line.trim()),
        Some("expect(balance).to_equal(75);")
    );
    assert_eq!(
        caller_lines
            .get(caller.line - *caller_first_line)
            .map(|line| line.trim()),
        Some(
            r#"but!("The cached balance matches the ledger", |check| { check_balance(balance).await; });"#
        )
    );
    assert!(embedded_json.contains("The cached balance matches the ledger"));
    assert!(embedded_json.contains("expect(balance).to_equal(75);"));
    assert!(embedded_json.contains("check_balance(balance).await;"));
}

fn record_single_attempt<'report>(
    address: &str,
    case: &'report SavedReportCase,
    attempts: &mut BTreeMap<String, &'report SavedAttemptResult>,
) {
    let SavedCaseOutcome::Ran { attempts: sequence } = &case.outcome else {
        panic!("Each async fixture case runs and saves an attempt");
    };
    assert!(sequence.earlier.is_empty());
    assert!(sequence.latest.completed_at.is_some());
    assert!(
        attempts
            .insert(address.to_owned(), &sequence.latest.result)
            .is_none()
    );
}

fn fixture_position(statement: &str, token: &str) -> SavedSourcePosition {
    let (line_index, line) = SCENARIOS
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == statement)
        .expect("The fixture contains the expected source line");
    let column_index = line
        .find(token)
        .expect("The source line contains the expected token");
    SavedSourcePosition {
        file: SCENARIOS_PATH.into(),
        line: line_index + 1,
        column: Some(column_index + 1),
    }
}
