//! Joins of catalog fragments and attempts saved in a run directory.

use std::convert::Infallible;
use std::ffi::OsStr;
use std::num::NonZeroUsize;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::panic_location::{
    AssertionLocation, PanicLocation, SourcePosition, StepCallSite,
};
use given_when_then::publish_json_file;
use given_when_then::scenario_catalog::{
    CatalogExample, CatalogFragment, CatalogScenario, Feature, FeatureSection, ScenarioBody,
    ScenarioCases, ScenarioCatalog, ScenarioRun, ScenarioSteps,
};
use serde_json::json;
use tempfile::TempDir;

use super::{
    AttemptPrints, AttemptSequence, BinaryEvidence, CaseOutcome, CasePass, CaseStatus, CodeFrame,
    DiscoveryEvidence, Exclusion, FlakyAttemptEvidence, FramedPoint, FramedPosition,
    GitReadFailure, IgnoredTests, IncompleteReason, JunitAttemptOutput, JunitCaseOutput,
    JunitOutput, JunitTestOutput, LibtestListings, LibtestRunKind, LocatedCaseKind,
    NativeAttemptResult, OutputGap, ProblemKind, ReportProblems, ReportSettings, RunFacts,
    RunOutputs, RunReport, RunReportRefusal, RunnerExit, SourceProvenance, StatusKind, TestOutput,
    TestRunner, TestSelection, WrittenCase, compare_run_readings, join_run_report,
    read_binary_catalogs, read_run_report, write_run_report_json,
};

const TOTAL: &str = "run_join_tests::scenario_report_ujoin_dtotal";
const STANDARD: &str = "run_join_tests::scenario_report_ujoin_ddiscount_example_standard_order";
const LARGE: &str = "run_join_tests::scenario_report_ujoin_ddiscount_example_large_order";
const EMPTY: &str = "run_join_tests::scenario_report_ujoin_dempty_uorder";

fn join_catalog() -> CatalogFragment {
    let single =
        |behavior: &str, sentence: &str, native_test: &str, steps| FeatureSection::Scenario {
            scenario: CatalogScenario {
                behavior: behavior.to_owned(),
                sentence: sentence.to_owned(),
                tags: Vec::new(),
                body: ScenarioBody::Written {
                    steps: Box::new(steps),
                    run: ScenarioRun::Runs,
                    cases: ScenarioCases::Single {
                        native_test: native_test.to_owned(),
                    },
                },
            },
        };
    CatalogFragment {
        module: module_path!().to_owned(),
        catalog: ScenarioCatalog {
            matchers: Vec::new(),
            features: vec![
                Feature {
                    name: "Receipts".to_owned(),
                    sections: vec![single(
                        "report_join.total",
                        "A receipt shows the order total",
                        TOTAL,
                        ScenarioSteps::primary(
                            "An order of two items".to_owned(),
                            "The receipt is printed".to_owned(),
                            "It shows the total".to_owned(),
                        ),
                    )],
                },
                Feature {
                    name: "Checkout".to_owned(),
                    sections: vec![
                        FeatureSection::Scenario {
                            scenario: CatalogScenario {
                                behavior: "report_join.discount".to_owned(),
                                sentence: "A member gets a discount".to_owned(),
                                tags: Vec::new(),
                                body: ScenarioBody::Written {
                                    steps: Box::new(discount_steps()),
                                    run: ScenarioRun::Runs,
                                    cases: ScenarioCases::Examples {
                                        rows: vec![
                                            CatalogExample {
                                                key: "standard_order".to_owned(),
                                                values: json!(10_000),
                                                native_test: STANDARD.to_owned(),
                                                steps: discount_steps(),
                                            },
                                            CatalogExample {
                                                key: "large_order".to_owned(),
                                                values: json!(25_000),
                                                native_test: LARGE.to_owned(),
                                                steps: discount_steps(),
                                            },
                                        ],
                                    },
                                },
                            },
                        },
                        single(
                            "report_join.empty_order",
                            "An empty order has no discount",
                            EMPTY,
                            ScenarioSteps::primary(
                                "An empty order".to_owned(),
                                "The member checks out".to_owned(),
                                "There is no discount".to_owned(),
                            ),
                        ),
                    ],
                },
            ],
        },
    }
}

fn discount_steps() -> ScenarioSteps {
    ScenarioSteps::primary(
        "A member's order".to_owned(),
        "The member checks out".to_owned(),
        "The discount is a tenth of the order".to_owned(),
    )
}

/// A run directory with `attempts/` and one catalog directory per binary.
struct RunDirectory {
    root: TempDir,
}

impl RunDirectory {
    fn new() -> Self {
        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = tempfile::tempdir_in(scratch).expect("The run has a directory");
        std::fs::create_dir(root.path().join("attempts"))
            .expect("The run has an attempts directory");
        Self { root }
    }

    fn path(&self) -> &Utf8Path {
        Utf8Path::from_path(self.root.path()).expect("A UTF-8 scratch path")
    }

    fn attempts(&self) -> Utf8PathBuf {
        self.path().join("attempts")
    }

    /// A binary with a saved catalog fragment and its test selection.
    fn binary(&self, id: &str, selection: TestSelection) -> BinaryEvidence {
        let catalog_directory = self.path().join("catalogs").join(id.replace("::", "-"));
        std::fs::create_dir_all(&catalog_directory).expect("The binary has a catalog directory");
        let fragment = join_catalog();
        publish_json_file(catalog_directory.as_std_path(), "catalog-", &fragment)
            .expect("The catalog is saved");
        read_binary_catalogs(id.to_owned(), selection, &catalog_directory)
            .expect("The catalog reads back")
    }

    fn save_passing_attempt(&self, case: &serde_json::Value) {
        let record = json!({
            "case": case,
            "outcome": {"kind": "passed"},
            "duration": {"secs": 0, "nanos": 10},
            "completed_at": "1970-01-01T00:00:01Z",
        });
        publish_json_file(self.attempts().as_std_path(), "scenario-", &record)
            .expect("The attempt is saved");
    }
}

fn run_facts() -> RunFacts {
    let at = "1970-01-01T00:00:00Z".parse().expect("A valid time");
    let unavailable = |command: &str| GitReadFailure::Exit {
        command: command.to_owned(),
        exit: RunnerExit::Code { code: 128 },
        stdout: Vec::new(),
        stderr: b"not a repository".to_vec(),
    };
    RunFacts {
        id: "run-19700101T000000Z-test".to_owned(),
        started_at: at,
        finished_at: at,
        runner: TestRunner::CargoTest,
        arguments: Vec::new(),
        identity: crate::RunIdentity::NotRecorded,
        discovery: DiscoveryEvidence::NotRecorded,
        source: SourceProvenance {
            commit: compare_run_readings(
                Err(unavailable("git rev-parse HEAD")),
                Err(unavailable("git rev-parse HEAD")),
            ),
            worktree: compare_run_readings(
                Err(unavailable("git status --porcelain=v1")),
                Err(unavailable("git status --porcelain=v1")),
            ),
        },
        binaries: Vec::new(),
        exit: RunnerExit::Code { code: 0 },
    }
}

fn cargo_test_outputs() -> RunOutputs {
    RunOutputs::NotCaptured {
        reason: OutputGap::CargoTest,
    }
}

fn settings() -> ReportSettings {
    ReportSettings {
        title: "Scenario report".to_owned(),
        slow_after: Duration::from_secs(5),
    }
}

/// A libtest list in its default pretty format.
fn listing(names: &[&str]) -> String {
    let lines: Vec<_> = names.iter().map(|name| format!("{name}: test")).collect();
    format!(
        "{}\n\n{} tests, 0 benchmarks\n",
        lines.join("\n"),
        names.len()
    )
}

fn selection(selected: &[&str], ignored: &[&str]) -> TestSelection {
    TestSelection::from_libtest(LibtestListings {
        discovered: &listing(&[TOTAL, STANDARD, LARGE, EMPTY]),
        selected: &listing(selected),
        ignored: &listing(ignored),
        ignored_tests: IgnoredTests::Skipped,
        run_kind: LibtestRunKind::IncludesTests,
    })
    .expect("The lists come from one binary")
}

fn single_outcome<'report>(report: &'report RunReport, behavior: &str) -> &'report CaseOutcome {
    report
        .located_cases()
        .into_iter()
        .find_map(|located| match located.case {
            LocatedCaseKind::Written {
                case: WrittenCase::Single { case },
                ..
            } if located.place.scenario.behavior == behavior => Some(&case.outcome),
            LocatedCaseKind::Written { .. }
            | LocatedCaseKind::ToDo
            | LocatedCaseKind::Skipped { .. } => None,
        })
        .unwrap_or_else(|| panic!("{behavior} is one case in the report"))
}

fn example_outcome<'report>(report: &'report RunReport, key: &str) -> &'report CaseOutcome {
    report
        .located_cases()
        .into_iter()
        .find_map(|located| match located.case {
            LocatedCaseKind::Written {
                case: WrittenCase::Example { example },
                ..
            } if located.place.scenario.behavior == "report_join.discount"
                && example.key == key =>
            {
                Some(&example.case.outcome)
            }
            LocatedCaseKind::Written { .. }
            | LocatedCaseKind::ToDo
            | LocatedCaseKind::Skipped { .. } => None,
        })
        .unwrap_or_else(|| panic!("The discount example {key} is in the report"))
}

/// A run that left out the large order and saved only the standard order's attempt.
fn run_skipping_the_large_order(run: &RunDirectory) -> RunReport {
    run.save_passing_attempt(
        &json!({"kind": "example", "behavior": "report_join.discount", "key": "standard_order"}),
    );
    let binary = run.binary("given-when-then", selection(&[TOTAL, STANDARD, EMPTY], &[]));
    join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect("The report joins")
}

#[test]
fn a_filtered_order_and_a_selected_order_without_a_result_are_distinct() {
    let run = RunDirectory::new();
    let report = run_skipping_the_large_order(&run);

    assert_eq!(
        expect_pass(example_outcome(&report, "standard_order")),
        CasePass::NoEarlierFailure
    );
    assert!(matches!(
        example_outcome(&report, "large_order"),
        CaseOutcome::NotRun {
            exclusion: Exclusion::NameFilter
        }
    ));
    assert!(matches!(
        single_outcome(&report, "report_join.empty_order"),
        CaseOutcome::Incomplete {
            reason: IncompleteReason::MissingResult,
            ..
        }
    ));
}

#[test]
fn a_stray_file_whose_name_is_not_utf8_leaves_the_passing_order_verified() {
    let run = RunDirectory::new();
    std::fs::write(
        run.attempts()
            .as_std_path()
            .join(OsStr::from_bytes(b"notes-\xff.txt")),
        "not an attempt",
    )
    .expect("The stray file can be saved");
    let report = run_skipping_the_large_order(&run);

    assert!(report.read_issues.is_empty(), "{:?}", report.read_issues);
    assert_eq!(
        expect_pass(example_outcome(&report, "standard_order")),
        CasePass::NoEarlierFailure
    );
}

#[test]
fn features_keep_the_order_the_catalog_declares_them_in() {
    let run = RunDirectory::new();
    let report = run_skipping_the_large_order(&run);

    let names: Vec<_> = report
        .features
        .iter()
        .map(|feature| feature.name.as_str())
        .collect();
    assert_eq!(names, ["Receipts", "Checkout"]);
}

#[test]
fn a_behavior_declared_in_two_binaries_is_refused_naming_both() {
    let run = RunDirectory::new();
    let library = run.binary("given-when-then", selection(&[TOTAL], &[]));
    let tests = run.binary("given-when-then::checkout", selection(&[TOTAL], &[]));

    let refusal = join_run_report(
        run_facts(),
        settings(),
        [library, tests],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect_err("One behavior in two binaries is refused");

    let RunReportRefusal::DuplicateBehavior {
        behavior,
        first_binary,
        second_binary,
    } = refusal
    else {
        panic!("A duplicate behavior: {refusal:?}");
    };
    assert_eq!(behavior, "report_join.total");
    assert_eq!(first_binary, "given-when-then");
    assert_eq!(second_binary, "given-when-then::checkout");
}

#[test]
fn an_ignored_test_in_a_run_that_skips_ignored_tests_is_not_run() {
    let run = RunDirectory::new();
    let binary = run.binary(
        "given-when-then",
        selection(&[TOTAL, STANDARD, LARGE, EMPTY], &[EMPTY]),
    );

    let report = join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect("The report joins");

    assert!(matches!(
        single_outcome(&report, "report_join.empty_order"),
        CaseOutcome::NotRun {
            exclusion: Exclusion::Ignored
        }
    ));
}

/// The output of a case that ran: its outcome must be `Ran`.
fn ran_output(outcome: &CaseOutcome) -> &TestOutput {
    let attempts = match outcome {
        CaseOutcome::Ran { attempts }
        | CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Ordered { attempts },
            ..
        } => attempts,
        CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::NativeSkipped { .. }
        | CaseOutcome::Incomplete { .. }
        | CaseOutcome::IncompleteRetry { .. }
        | CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Unverified { .. },
            ..
        } => panic!("The case ran: {outcome:?}"),
    };
    match attempts.latest().output {
        AttemptPrints::Assigned(output) => output,
        AttemptPrints::Unassigned(capture) => {
            panic!("The fixture's output matches the saved attempts: {capture:?}")
        }
    }
}

#[test]
fn a_case_that_ran_takes_the_junit_output_of_its_own_binary_and_test() {
    let run = RunDirectory::new();
    run.save_passing_attempt(&json!({"kind": "single", "behavior": "report_join.total"}));
    run.save_passing_attempt(
        &json!({"kind": "example", "behavior": "report_join.discount", "key": "standard_order"}),
    );
    let binary = run.binary("given-when-then", selection(&[TOTAL, STANDARD], &[]));
    let junit = run.path().join("junit.xml");
    let captured = |binary: &str, test: &str| JunitTestOutput {
        binary: binary.to_owned(),
        test: test.to_owned(),
        capture: JunitCaseOutput::Completed(AttemptSequence {
            latest: JunitAttemptOutput {
                result: NativeAttemptResult::Passed,
                output: JunitOutput::Captured {
                    stdout: format!("{test} printed"),
                    stderr: String::new(),
                },
            },
            earlier: Vec::new(),
        }),
    };
    let outputs = RunOutputs::Junit {
        path: junit.clone(),
        tests: vec![
            captured("given-when-then::checkout", STANDARD),
            captured("given-when-then", TOTAL),
        ],
    };

    let report = join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        outputs,
    )
    .expect("The report joins");

    let TestOutput::Captured { stdout, stderr } =
        ran_output(single_outcome(&report, "report_join.total"))
    else {
        panic!("The total's output is in the JUnit report");
    };
    assert_eq!(stdout, &format!("{TOTAL} printed"));
    assert_eq!(stderr, "");
    let TestOutput::NotCaptured {
        reason: OutputGap::NotInJunit { path },
    } = ran_output(example_outcome(&report, "standard_order"))
    else {
        panic!("Only another binary's test of that name is in the JUnit report");
    };
    assert_eq!(path, &junit);
}

#[test]
fn every_case_that_ran_carries_the_reason_the_run_has_no_output() {
    let run = RunDirectory::new();
    let report = run_skipping_the_large_order(&run);

    assert!(matches!(
        ran_output(example_outcome(&report, "standard_order")),
        TestOutput::NotCaptured {
            reason: OutputGap::CargoTest
        }
    ));
}

/// Where the latest panic of a case that ran happened, as the report framed it.
fn panic_location(outcome: &CaseOutcome) -> &PanicLocation<FramedPosition> {
    match outcome {
        CaseOutcome::Ran { attempts, .. }
        | CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Ordered { attempts, .. },
            ..
        } => match attempts.latest_panic() {
            Some((_, panic)) => &panic.location,
            None => panic!("The case panicked: {outcome:?}"),
        },
        CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::NativeSkipped { .. }
        | CaseOutcome::Incomplete { .. }
        | CaseOutcome::IncompleteRetry { .. }
        | CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Unverified { .. },
            ..
        } => {
            panic!("The case ran: {outcome:?}")
        }
    }
}

#[test]
fn a_panic_and_its_call_site_keep_their_saved_source_lines() {
    let run = RunDirectory::new();
    std::fs::create_dir(run.path().join("tests")).expect("The workspace has a tests folder");
    std::fs::write(
        run.path().join("tests/receipts.rs"),
        "let items = [300, 700];\nlet total = 900;\nassert_eq!(total, 1_000);\n",
    )
    .expect("The scenario's source is saved");
    std::fs::write(
        run.path().join("tests/checkout.rs"),
        "then!(\"The receipt shows the total\", {\n    check_total();\n});\n",
    )
    .expect("The calling step's source is saved");
    let record = json!({
        "case": {"kind": "single", "behavior": "report_join.total"},
        "outcome": {
            "kind": "panicked",
            "step": "then",
            "message": {"kind": "text", "text": "total was 900"},
            "location": {"kind": "at", "position": { "file": "tests/receipts.rs", "line": 3, "column": 1 }, "call_site": { "kind": "called", "file": "tests/checkout.rs", "line": 2, "column": 5 }},
        },
        "duration": {"secs": 0, "nanos": 10},
        "completed_at": "1970-01-01T00:00:01Z",
    });
    publish_json_file(run.attempts().as_std_path(), "scenario-", &record)
        .expect("The attempt is saved");
    let binary = run.binary("given-when-then", selection(&[TOTAL], &[]));

    let report = join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect("The report joins");
    let saved_path = run.path().join("report.json");
    let saved = std::fs::File::create(&saved_path).expect("The report has a file");
    write_run_report_json(&report, saved).expect("The report is saved");
    let read_back = read_run_report(&saved_path).expect("The saved report reads back");

    let framed = PanicLocation::At {
        position: FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/receipts.rs".into(),
                line: 3,
                column: 1,
            },
            read_from: run.path().join("tests/receipts.rs"),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::MIN,
                lines: vec![
                    "let items = [300, 700];".to_owned(),
                    "let total = 900;".to_owned(),
                    "assert_eq!(total, 1_000);".to_owned(),
                ],
            },
        }),
        call_site: StepCallSite::Called(FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/checkout.rs".into(),
                line: 2,
                column: 5,
            },
            read_from: run.path().join("tests/checkout.rs"),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::MIN,
                lines: vec![
                    "then!(\"The receipt shows the total\", {".to_owned(),
                    "    check_total();".to_owned(),
                    "});".to_owned(),
                ],
            },
        })),
    };
    assert_eq!(
        panic_location(single_outcome(&report, "report_join.total")),
        &framed
    );
    assert_eq!(
        panic_location(single_outcome(&read_back, "report_join.total")),
        &framed
    );
}

impl RunDirectory {
    fn save_attempt(
        &self,
        case: &serde_json::Value,
        outcome: &serde_json::Value,
        completed_at: &str,
    ) {
        let record = json!({
            "case": case,
            "outcome": outcome,
            "duration": {"secs": 0, "nanos": 10},
            "completed_at": completed_at,
        });
        publish_json_file(self.attempts().as_std_path(), "scenario-", &record)
            .expect("The attempt is saved");
    }
}

fn not_yet_proven_json(expected: &str, received: &str, file: &str, line: u32) -> serde_json::Value {
    json!({
        "kind": "not_yet_proven",
        "failure": {
            "matcher": "to_equal",
            "expected": expected,
            "received": received,
        },
        "location": {
            "position": { "file": file, "line": line, "column": 5 },
            "call_site": { "kind": "in_step" },
        },
    })
}

fn unexpected_pass_json(
    expected: &str,
    received: &str,
    file: &str,
    line: u32,
) -> serde_json::Value {
    json!({
        "kind": "unexpected_pass",
        "assertion": {
            "matcher": "to_equal",
            "expected": expected,
            "received": received,
        },
        "location": {
            "position": { "file": file, "line": line, "column": 5 },
            "call_site": { "kind": "in_step" },
        },
    })
}

fn panicked_json(text: &str, file: &str, line: u32) -> serde_json::Value {
    json!({
        "kind": "panicked",
        "step": "then",
        "message": { "kind": "text", "text": text },
        "location": {
            "kind": "at",
            "position": { "file": file, "line": line, "column": 5 },
            "call_site": { "kind": "in_step" },
        },
    })
}

fn expected_receipt_assertion_location(root: &Utf8Path) -> AssertionLocation<FramedPosition> {
    AssertionLocation {
        position: FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/receipts.rs".into(),
                line: 1,
                column: 1,
            },
            read_from: root.join("tests/receipts.rs"),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::MIN,
                lines: vec![
                    "expect(900).failing().to_equal(1000);".to_owned(),
                    "expect(1000).failing().to_equal(1000);".to_owned(),
                ],
            },
        }),
        call_site: StepCallSite::Called(FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/checkout.rs".into(),
                line: 2,
                column: 5,
            },
            read_from: root.join("tests/checkout.rs"),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::MIN,
                lines: vec![
                    "then!(\"The total matches\", {".to_owned(),
                    "    check_total();".to_owned(),
                    "});".to_owned(),
                ],
            },
        })),
    }
}

fn expect_unexpected_pass(
    outcome: &CaseOutcome,
) -> &given_when_then::scenario_run::UnexpectedPass<FramedPosition> {
    match outcome.status::<Infallible>() {
        CaseStatus::UnexpectedPass {
            unexpected_pass, ..
        } => unexpected_pass,
        CaseStatus::Failed { .. }
        | CaseStatus::Incomplete { .. }
        | CaseStatus::NotYetProven { .. }
        | CaseStatus::Passed(_)
        | CaseStatus::NotRun { .. } => panic!(
            "Expected UnexpectedPass status, got {:?}",
            outcome.status::<Infallible>()
        ),
    }
}

fn expect_not_yet_proven(
    outcome: &CaseOutcome,
) -> &given_when_then::scenario_run::ExpectedFailure<FramedPosition> {
    match outcome.status::<Infallible>() {
        CaseStatus::NotYetProven {
            expected_failure, ..
        } => expected_failure,
        CaseStatus::Failed { .. }
        | CaseStatus::UnexpectedPass { .. }
        | CaseStatus::Incomplete { .. }
        | CaseStatus::Passed(_)
        | CaseStatus::NotRun { .. } => panic!(
            "Expected NotYetProven status, got {:?}",
            outcome.status::<Infallible>()
        ),
    }
}

fn expect_pass(outcome: &CaseOutcome) -> CasePass {
    match outcome.status::<Infallible>() {
        CaseStatus::Passed(pass) => pass,
        CaseStatus::Failed { .. }
        | CaseStatus::UnexpectedPass { .. }
        | CaseStatus::Incomplete { .. }
        | CaseStatus::NotYetProven { .. }
        | CaseStatus::NotRun { .. } => panic!(
            "Expected Passed status, got {:?}",
            outcome.status::<Infallible>()
        ),
    }
}

#[test]
fn not_yet_proven_and_unexpected_pass_frame_locations_and_exclude_not_yet_proven_from_problems() {
    let run = RunDirectory::new();
    std::fs::create_dir(run.path().join("tests")).expect("The workspace has a tests folder");
    std::fs::write(
        run.path().join("tests/receipts.rs"),
        "expect(900).failing().to_equal(1000);\nexpect(1000).failing().to_equal(1000);\n",
    )
    .expect("The scenario source is saved");
    std::fs::write(
        run.path().join("tests/checkout.rs"),
        "then!(\"The total matches\", {\n    check_total();\n});\n",
    )
    .expect("The caller source is saved");

    run.save_attempt(
        &json!({"kind": "single", "behavior": "report_join.total"}),
        &json!({
            "kind": "not_yet_proven",
            "failure": { "matcher": "to_equal", "expected": "1000", "received": "900" },
            "location": {
                "position": { "file": "tests/receipts.rs", "line": 1, "column": 1 },
                "call_site": { "kind": "called", "file": "tests/checkout.rs", "line": 2, "column": 5 },
            },
        }),
        "1970-01-01T00:00:01Z",
    );
    run.save_attempt(
        &json!({"kind": "single", "behavior": "report_join.empty_order"}),
        &unexpected_pass_json("1000", "1000", "tests/receipts.rs", 2),
        "1970-01-01T00:00:02Z",
    );
    let binary = run.binary("given-when-then", selection(&[TOTAL, EMPTY], &[]));

    let report = join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect("The report joins");

    let saved_path = run.path().join("report.json");
    let saved = std::fs::File::create(&saved_path).expect("The report has a file");
    write_run_report_json(&report, saved).expect("The report writes");
    let read_back = read_run_report(&saved_path).expect("The report decodes");

    let expected_failure = expect_not_yet_proven(single_outcome(&read_back, "report_join.total"));
    assert_eq!(expected_failure.failure.expected, "1000");
    assert_eq!(expected_failure.failure.received, "900");
    assert_eq!(
        expected_failure.location,
        expected_receipt_assertion_location(run.path())
    );

    let unexpected_pass =
        expect_unexpected_pass(single_outcome(&read_back, "report_join.empty_order"));
    assert_eq!(unexpected_pass.assertion.expected, "1000");
    assert_eq!(unexpected_pass.assertion.received, "1000");

    let problems = match read_back.problems() {
        ReportProblems::Found { problems } => problems,
        ReportProblems::NoProblems => panic!("The unexpected pass is listed as a problem"),
    };
    assert_eq!(problems.len(), 1);
    assert_eq!(
        problems[0].place.scenario.behavior,
        "report_join.empty_order"
    );
    match problems[0].problem {
        ProblemKind::UnexpectedPass { .. } => {}
        ProblemKind::Failed { .. } | ProblemKind::Incomplete { .. } => {
            panic!(
                "Expected UnexpectedPass problem, got {:?}",
                problems[0].problem
            )
        }
    }
}

fn save_retry_attempts(run: &RunDirectory) {
    let total = json!({"kind": "single", "behavior": "report_join.total"});
    let standard =
        json!({"kind": "example", "behavior": "report_join.discount", "key": "standard_order"});
    let large =
        json!({"kind": "example", "behavior": "report_join.discount", "key": "large_order"});
    let empty = json!({"kind": "single", "behavior": "report_join.empty_order"});

    for (case, outcome, at) in [
        (
            &total,
            panicked_json("first panic", "a.rs", 1),
            "1970-01-01T00:00:01Z",
        ),
        (
            &total,
            panicked_json("second panic", "a.rs", 2),
            "1970-01-01T00:00:02Z",
        ),
        (
            &total,
            unexpected_pass_json("1", "1", "a.rs", 3),
            "1970-01-01T00:00:03Z",
        ),
        (
            &total,
            not_yet_proven_json("1", "0", "a.rs", 4),
            "1970-01-01T00:00:04Z",
        ),
        (&total, json!({"kind": "passed"}), "1970-01-01T00:00:05Z"),
        (
            &standard,
            unexpected_pass_json("10", "10", "a.rs", 10),
            "1970-01-01T00:00:01Z",
        ),
        (
            &standard,
            unexpected_pass_json("20", "20", "a.rs", 20),
            "1970-01-01T00:00:02Z",
        ),
        (
            &standard,
            not_yet_proven_json("30", "0", "a.rs", 30),
            "1970-01-01T00:00:03Z",
        ),
        (&standard, json!({"kind": "passed"}), "1970-01-01T00:00:04Z"),
        (
            &large,
            not_yet_proven_json("100", "90", "a.rs", 40),
            "1970-01-01T00:00:01Z",
        ),
        (
            &large,
            not_yet_proven_json("200", "190", "a.rs", 41),
            "1970-01-01T00:00:02Z",
        ),
        (&large, json!({"kind": "passed"}), "1970-01-01T00:00:03Z"),
        (&empty, json!({"kind": "passed"}), "1970-01-01T00:00:01Z"),
    ] {
        run.save_attempt(case, &outcome, at);
    }
}

#[test]
fn recorded_failures_before_a_final_pass_are_kept_as_recovery() {
    let run = RunDirectory::new();
    save_retry_attempts(&run);

    let binary = run.binary(
        "given-when-then",
        selection(&[TOTAL, STANDARD, LARGE, EMPTY], &[]),
    );
    let report = join_run_report(
        run_facts(),
        settings(),
        [binary],
        &run.attempts(),
        run.path(),
        cargo_test_outputs(),
    )
    .expect("The report joins");

    for (outcome, count) in [
        (single_outcome(&report, "report_join.total"), 3),
        (example_outcome(&report, "standard_order"), 2),
    ] {
        assert_eq!(
            expect_pass(outcome),
            CasePass::Recovered {
                failed_attempts: NonZeroUsize::new(count).expect("The case had failed attempts"),
            },
        );
    }
    assert_eq!(
        expect_pass(example_outcome(&report, "large_order")),
        CasePass::NoEarlierFailure
    );
    assert_eq!(
        expect_pass(single_outcome(&report, "report_join.empty_order")),
        CasePass::NoEarlierFailure
    );

    let counts: Vec<(StatusKind, usize)> = report
        .status_counts()
        .into_iter()
        .map(|count| (count.kind, count.cases.get()))
        .collect();
    assert_eq!(counts, vec![(StatusKind::Passed, 4)]);
}
