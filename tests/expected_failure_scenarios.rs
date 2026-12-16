use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use given_when_then::expectation::{ExpectationFailure, UnexpectedPassAssertion};
use given_when_then::panic_location::{
    AssertionLocation, PanicLocation, SourcePosition, StepCallSite,
};
use given_when_then::scenario_run::{
    AttemptOutcome, ExpectedFailure, PanicMessage, PanicStep, RECORD_DIRECTORY_VARIABLE,
    RecordedStep, RecordedStepPosition, ScenarioCase, ScenarioRecord, StepPhase, UnexpectedPass,
};
use given_when_then::{ThenCheck, expect};
use serde::Serialize;

fn equality_matcher_id() -> given_when_then::MatcherId {
    serde_json::from_str(r#""to_equal""#).expect("The legacy equality matcher ID decodes")
}

const HELPER_MISMATCH_LINE: u32 = line!() + 2;
fn expect_discount_failing_in_helper(check: &ThenCheck<'_>, received: u32, expected: u32) {
    check.expect(received).failing().to_equal(expected);
}

const HELPER_PASS_LINE: u32 = line!() + 2;
fn expect_passing_discount_in_helper(check: &ThenCheck<'_>, received: u32, expected: u32) {
    check.expect(received).failing().to_equal(expected);
}

fn marker_line(marker: &str) -> u32 {
    let source = include_str!("expected_failure_scenarios.rs");
    let index = source
        .lines()
        .position(|line| line.contains(marker))
        .expect("The test source marker exists");
    u32::try_from(index + 1).expect("Line numbers fit in u32")
}

#[given_when_then::feature("Expected failure markers")]
mod expected_failure_markers {
    use super::{
        Serialize, expect, expect_discount_failing_in_helper, expect_passing_discount_in_helper,
        fail_step,
    };

    #[derive(Serialize)]
    struct DiscountExample {
        subtotal_cents: u32,
        expected_discount_cents: u32,
    }

    #[scenario(
        behavior = "failing.mismatched",
        "A failing expectation mismatches and lets the case pass"
    )]
    fn mismatched() {
        given!("An unimplemented discount calculation", {
            let subtotal = 10_000_u32;
        });
        when!("The checkout runs", {
            let discount = subtotal / 20;
        });
        then!(
            "The failing expectation records the mismatch and subsequent assertions still run",
            |check| {
                check.expect(discount).failing().to_equal(1_000_u32); // marker: direct_mismatch
                expect(subtotal).to_equal(10_000_u32);
            }
        );
    }

    #[scenario(
        behavior = "failing.helper_mismatch",
        "A helper calling failing resolves back to Then"
    )]
    fn helper_mismatch() {
        given!("An unimplemented helper calculation", {
            let subtotal = 10_000_u32;
        });
        when!("The helper value is computed", {
            let discount = subtotal / 20;
        });
        then!(
            "The helper failing comparison resolves its caller line",
            |check| {
                expect_discount_failing_in_helper(check, discount, 1_000_u32); // marker: helper_call_mismatch
            }
        );
    }

    #[scenario(
        behavior = "failing.unexpected_pass_example",
        "An example whose failing expectation now passes fails the test"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn unexpected_pass_example(case: &DiscountExample) {
        examples! {
            large_order => DiscountExample {
                subtotal_cents: 25_000,
                expected_discount_cents: 2_500,
            },
        }
        given!("A member has a cart worth <subtotal_cents> cents", {
            let subtotal = case.subtotal_cents;
        });
        when!("The discount is computed", {
            let discount = subtotal / 10;
        });
        then!(
            "The receipt matches <expected_discount_cents> cents",
            |check| {
                check
                    .expect(discount)
                    .failing()
                    .to_equal(case.expected_discount_cents); // marker: unexpected_pass_example
            }
        );
    }

    #[scenario(
        behavior = "failing.unexpected_pass_single",
        "A single case whose failing expectation now passes fails the test"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn unexpected_pass_single() {
        given!("A cart worth 10000 cents", {
            let subtotal = 10_000_u32;
        });
        when!("The discount is computed", {
            let discount = subtotal / 10;
        });
        then!("The receipt matches 1000 cents", |check| {
            check.expect(discount).failing().to_equal(1_000_u32); // marker: unexpected_pass_single
        });
    }

    #[scenario(
        behavior = "failing.helper_unexpected_pass",
        "A helper calling failing that now passes resolves back to Then"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn helper_unexpected_pass() {
        given!("A cart worth 10000 cents", {
            let subtotal = 10_000_u32;
        });
        when!("The discount is computed", {
            let discount = subtotal / 10;
        });
        then!(
            "The helper unexpected pass resolves its caller line",
            |check| {
                expect_passing_discount_in_helper(check, discount, 1_000_u32); // marker: helper_call_pass
            }
        );
    }

    #[scenario(
        behavior = "failing.broken_given",
        "A panic in Given fails as a real panic"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn broken_given() {
        given!("Setup breaks", {
            fail_step("broken given setup");
        });
        when!("Nothing runs", {});
        then!("Unreached", |check| {
            check.expect(1_u32).failing().to_equal(2_u32);
        });
    }

    #[scenario(
        behavior = "failing.broken_when",
        "A panic in When fails as a real panic"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn broken_when() {
        given!("Valid setup", {});
        when!("Action breaks", {
            fail_step("broken when action");
        });
        then!("Unreached", |check| {
            check.expect(1_u32).failing().to_equal(2_u32);
        });
    }

    #[scenario(
        behavior = "failing.unrelated_after_mismatch",
        "An unrelated assertion failing after a failing mismatch wins as a real panic"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn unrelated_after_mismatch() {
        given!("Setup", {});
        when!("Action", {});
        then!(
            "Failing mismatches then an ordinary assertion fails",
            |check| {
                check.expect(500_u32).failing().to_equal(1_000_u32);
                expect(1_u32).to_equal(2_u32);
            }
        );
    }

    #[scenario(
        behavior = "failing.unrelated_after_pass",
        "An unrelated assertion failing after a failing pass wins as a real panic"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn unrelated_after_pass() {
        given!("Setup", {});
        when!("Action", {});
        then!("Failing passes then an ordinary assertion fails", |check| {
            check.expect(1_000_u32).failing().to_equal(1_000_u32);
            expect(1_u32).to_equal(2_u32);
        });
    }

    #[scenario(
        behavior = "failing.unrelated_before_failing",
        "An unrelated assertion failing before failing wins as a real panic"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn unrelated_before_failing() {
        given!("Setup", {});
        when!("Action", {});
        then!("Ordinary assertion fails before failing runs", |check| {
            expect(1_u32).to_equal(2_u32);
            check.expect(500_u32).failing().to_equal(1_000_u32);
        });
    }

    #[scenario(
        behavior = "failing.duplicate_after_mismatch",
        "Calling failing twice in Then fails immediately after a mismatch"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn duplicate_after_mismatch() {
        given!("Setup", {});
        when!("Action", {});
        then!("Two failing comparisons run", |check| {
            check.expect(1_u32).failing().to_equal(2_u32); // marker: first_duplicate_mismatch
            check.expect(3_u32).failing().to_equal(4_u32); // marker: second_duplicate_mismatch
        });
    }

    #[scenario(
        behavior = "failing.duplicate_after_pass",
        "Calling failing twice in Then fails immediately after a pass"
    )]
    #[ignore = "Exercised in a subprocess by integration tests"]
    fn duplicate_after_pass() {
        given!("Setup", {});
        when!("Action", {});
        then!("Two failing comparisons run after a pass", |check| {
            check.expect(1_u32).failing().to_equal(1_u32); // marker: first_duplicate_pass
            check.expect(3_u32).failing().to_equal(3_u32); // marker: second_duplicate_pass
        });
    }
}

fn fail_step(message: &str) {
    assert!(message.is_empty(), "{message}");
}

#[derive(Clone, Copy)]
enum TestFilter {
    Default,
    Ignored,
}

fn run_recorded_test(test_name: &str, filter: TestFilter) -> (Output, ScenarioRecord<String>) {
    let scratch = std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let run = tempfile::tempdir_in(scratch).expect("A run directory can be created");
    let mut command = Command::new(
        std::env::current_exe().expect("The integration test executable path is available"),
    );
    command
        .env(RECORD_DIRECTORY_VARIABLE, run.path())
        .arg("--exact")
        .arg(test_name)
        .arg("--nocapture")
        .arg("--test-threads=1");
    match filter {
        TestFilter::Default => {}
        TestFilter::Ignored => {
            command.arg("--ignored");
        }
    }
    let output = command.output().expect("The scenario test subprocess runs");
    let record = read_single_attempt(run.path());
    (output, record)
}

fn read_single_attempt(directory: &Path) -> ScenarioRecord<String> {
    let [entry] = fs::read_dir(directory)
        .expect("The result directory can be read")
        .collect::<Vec<_>>()
        .try_into()
        .expect("One attempt is saved");
    serde_json::from_reader(
        fs::File::open(entry.expect("The attempt has a file").path())
            .expect("The result file can be opened"),
    )
    .expect("The result file is a saved attempt")
}

#[cfg(not(target_env = "msvc"))]
fn assert_helper_call_site(call_site: &StepCallSite, expected_line: u32) {
    match call_site {
        StepCallSite::Called(position) => {
            assert_eq!(position.file.as_str(), file!());
            assert_eq!(position.line, expected_line);
        }
        StepCallSite::InStep | StepCallSite::NotFound(_) => {
            panic!("Expected helper call site at line {expected_line}, got {call_site:?}")
        }
    }
}

#[cfg(target_env = "msvc")]
fn assert_helper_call_site(call_site: &StepCallSite, expected_line: u32) {
    use given_when_then::panic_location::{CallSiteNotFound, FrameFact, FrameFile};

    match call_site {
        StepCallSite::NotFound(CallSiteNotFound::NoMatchingFrame { frames, .. }) => {
            let found = frames
                .iter()
                .flat_map(|frame| &frame.symbols)
                .any(|symbol| match &symbol.file {
                    FrameFact::Known {
                        value: FrameFile::Utf8 { path },
                    } => {
                        path.as_std_path().ends_with(file!())
                            && symbol.line
                                == FrameFact::Known {
                                    value: expected_line,
                                }
                    }
                    FrameFact::Known {
                        value: FrameFile::NonUtf8 { .. },
                    }
                    | FrameFact::NotReported => false,
                });
            assert!(
                found,
                "Expected frame for helper call at line {expected_line}"
            );
        }
        StepCallSite::InStep
        | StepCallSite::Called(_)
        | StepCallSite::NotFound(CallSiteNotFound::StepNotEntered { .. }) => {
            panic!("The dbghelp backend does not report source columns: {call_site:?}")
        }
    }
}

#[test]
fn a_failing_mismatch_in_then_passes_the_native_test_and_records_not_yet_proven() {
    let expected_line = marker_line("// marker: direct_mismatch");
    let (output, record) =
        run_recorded_test("expected_failure_markers::mismatched", TestFilter::Default);
    assert!(
        output.status.success(),
        "Mismatching `.failing()` should pass the native test; stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        record.case,
        ScenarioCase::Single {
            behavior: "failing.mismatched".to_owned(),
        }
    );
    assert_eq!(
        record.outcome,
        AttemptOutcome::NotYetProven(Box::new(ExpectedFailure {
            step: RecordedStepPosition::Primary,
            failure: ExpectationFailure {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "500".to_owned(),
            },
            location: AssertionLocation {
                position: SourcePosition {
                    file: file!().into(),
                    line: expected_line,
                    column: 50,
                },
                call_site: StepCallSite::InStep,
            },
            because: None,
        }))
    );
}

#[test]
fn an_unexpected_pass_in_an_example_records_before_failing_and_prints_case_and_location() {
    let expected_line = marker_line("// marker: unexpected_pass_example");
    let (output, record) = run_recorded_test(
        "expected_failure_markers::unexpected_pass_example::large_order",
        TestFilter::Ignored,
    );
    assert!(
        !output.status.success(),
        "Unexpectedly passing `.failing()` must fail the native test"
    );
    assert_eq!(
        record.case,
        ScenarioCase::Example {
            behavior: "failing.unexpected_pass_example".to_owned(),
            key: "large_order".to_owned(),
        }
    );
    assert_eq!(
        record.outcome,
        AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
            step: RecordedStepPosition::Primary,
            assertion: UnexpectedPassAssertion {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "2500".to_owned(),
                received: "2500".to_owned(),
            },
            location: AssertionLocation {
                position: SourcePosition {
                    file: file!().into(),
                    line: expected_line,
                    column: 22,
                },
                call_site: StepCallSite::InStep,
            },
            because: None,
        }))
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("failing.unexpected_pass_example"),
        "stderr must name the behavior:\n{stderr}"
    );
    assert!(
        stderr.contains("large_order"),
        "stderr must name the example key:\n{stderr}"
    );
    assert!(
        stderr.contains(&format!("{}:{expected_line}:22", file!())),
        "stderr must name the assertion file:line:col:\n{stderr}"
    );
    assert!(
        stderr.contains("expect(received).failing().to_equal(expected)"),
        "stderr must name the assertion:\n{stderr}"
    );
    assert!(
        stderr.contains(".failing()"),
        "stderr must tell the author `.failing()` can be removed:\n{stderr}"
    );
}

#[test]
fn an_unexpected_pass_in_a_single_case_records_outcome() {
    let expected_line = marker_line("// marker: unexpected_pass_single");
    let (output, record) = run_recorded_test(
        "expected_failure_markers::unexpected_pass_single",
        TestFilter::Ignored,
    );
    assert!(
        !output.status.success(),
        "Unexpectedly passing `.failing()` must fail the native test"
    );
    assert_eq!(
        record.case,
        ScenarioCase::Single {
            behavior: "failing.unexpected_pass_single".to_owned(),
        }
    );
    assert_eq!(
        record.outcome,
        AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
            step: RecordedStepPosition::Primary,
            assertion: UnexpectedPassAssertion {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "1000".to_owned(),
            },
            location: AssertionLocation {
                position: SourcePosition {
                    file: file!().into(),
                    line: expected_line,
                    column: 46,
                },
                call_site: StepCallSite::InStep,
            },
            because: None,
        }))
    );
}

#[test]
fn broken_setup_or_unrelated_then_failures_always_record_panicked() {
    let (given_out, given_rec) = run_recorded_test(
        "expected_failure_markers::broken_given",
        TestFilter::Ignored,
    );
    assert!(!given_out.status.success());
    match given_rec.outcome {
        AttemptOutcome::Panicked(panic) => {
            assert_eq!(
                panic.step,
                PanicStep::InStep(RecordedStep::primary(StepPhase::Given))
            );
            assert_eq!(
                panic.message,
                PanicMessage::Text {
                    text: "broken given setup".to_owned(),
                }
            );
        }
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_)
        | AttemptOutcome::UnexpectedPass(_)
        | AttemptOutcome::Failed { .. } => panic!("Expected Panicked in Given"),
    }

    let (when_out, when_rec) =
        run_recorded_test("expected_failure_markers::broken_when", TestFilter::Ignored);
    assert!(!when_out.status.success());
    match when_rec.outcome {
        AttemptOutcome::Panicked(panic) => {
            assert_eq!(
                panic.step,
                PanicStep::InStep(RecordedStep::primary(StepPhase::When))
            );
            assert_eq!(
                panic.message,
                PanicMessage::Text {
                    text: "broken when action".to_owned(),
                }
            );
        }
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_)
        | AttemptOutcome::UnexpectedPass(_)
        | AttemptOutcome::Failed { .. } => panic!("Expected Panicked in When"),
    }

    for test_name in [
        "expected_failure_markers::unrelated_after_mismatch",
        "expected_failure_markers::unrelated_after_pass",
        "expected_failure_markers::unrelated_before_failing",
    ] {
        let (output, record) = run_recorded_test(test_name, TestFilter::Ignored);
        assert!(!output.status.success(), "{test_name} must fail");
        match record.outcome {
            AttemptOutcome::Panicked(panic) => {
                assert_eq!(
                    panic.step,
                    PanicStep::InStep(RecordedStep::primary(StepPhase::Then))
                );
                assert_eq!(
                    panic.message,
                    PanicMessage::Expectation(ExpectationFailure {
                        matcher: equality_matcher_id(),
                        polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                        expected: "2".to_owned(),
                        received: "1".to_owned(),
                    })
                );
            }
            AttemptOutcome::Passed
            | AttemptOutcome::Skipped { .. }
            | AttemptOutcome::NotYetProven(_)
            | AttemptOutcome::UnexpectedPass(_)
            | AttemptOutcome::Failed { .. } => {
                panic!("{test_name} must record Panicked, got {:?}", record.outcome)
            }
        }
    }
}

#[test]
fn a_second_failing_comparison_in_then_fails_immediately_naming_the_first_location() {
    for (test_name, first_line, second_line) in [
        (
            "expected_failure_markers::duplicate_after_mismatch",
            marker_line("// marker: first_duplicate_mismatch"),
            marker_line("// marker: second_duplicate_mismatch"),
        ),
        (
            "expected_failure_markers::duplicate_after_pass",
            marker_line("// marker: first_duplicate_pass"),
            marker_line("// marker: second_duplicate_pass"),
        ),
    ] {
        let (output, record) = run_recorded_test(test_name, TestFilter::Ignored);
        assert!(!output.status.success(), "{test_name} must fail");
        match record.outcome {
            AttemptOutcome::Panicked(panic) => {
                assert_eq!(
                    panic.step,
                    PanicStep::InStep(RecordedStep::primary(StepPhase::Then))
                );
                match panic.message {
                    PanicMessage::Text { text } => {
                        assert!(
                            text.contains(
                                "only one `.failing()` comparison is allowed per scenario case"
                            ),
                            "{text}"
                        );
                        assert!(
                            text.contains(&format!("{}:{first_line}:", file!())),
                            "Message must name first `.failing()` file:line:col: {text}"
                        );
                    }
                    PanicMessage::Expectation(_)
                    | PanicMessage::RefusedExpectation(_)
                    | PanicMessage::NotText => {
                        panic!("Expected text panic message")
                    }
                }
                match panic.location {
                    PanicLocation::At {
                        position,
                        call_site,
                    } => {
                        assert_eq!(position.file.as_str(), file!());
                        assert_eq!(position.line, second_line);
                        assert_eq!(call_site, StepCallSite::InStep);
                    }
                    PanicLocation::Missing(reason) => panic!("Expected location, got {reason:?}"),
                }
            }
            AttemptOutcome::Passed
            | AttemptOutcome::Skipped { .. }
            | AttemptOutcome::NotYetProven(_)
            | AttemptOutcome::UnexpectedPass(_)
            | AttemptOutcome::Failed { .. } => {
                panic!("{test_name} must record Panicked")
            }
        }
    }
}

#[test]
fn helper_failing_comparisons_resolve_call_site_back_to_then() {
    let mismatch_call_line = marker_line("// marker: helper_call_mismatch");
    let pass_call_line = marker_line("// marker: helper_call_pass");

    let (mismatch_out, mismatch_rec) = run_recorded_test(
        "expected_failure_markers::helper_mismatch",
        TestFilter::Default,
    );
    assert!(mismatch_out.status.success());
    match mismatch_rec.outcome {
        AttemptOutcome::NotYetProven(expected_failure) => {
            assert_eq!(expected_failure.location.position.file.as_str(), file!());
            assert_eq!(
                expected_failure.location.position.line,
                HELPER_MISMATCH_LINE
            );
            assert_helper_call_site(&expected_failure.location.call_site, mismatch_call_line);
        }
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::UnexpectedPass(_)
        | AttemptOutcome::Panicked(_)
        | AttemptOutcome::Failed { .. } => panic!("Expected NotYetProven"),
    }

    let (pass_out, pass_rec) = run_recorded_test(
        "expected_failure_markers::helper_unexpected_pass",
        TestFilter::Ignored,
    );
    assert!(!pass_out.status.success());
    match pass_rec.outcome {
        AttemptOutcome::UnexpectedPass(unexpected_pass) => {
            assert_eq!(unexpected_pass.location.position.file.as_str(), file!());
            assert_eq!(unexpected_pass.location.position.line, HELPER_PASS_LINE);
            assert_helper_call_site(&unexpected_pass.location.call_site, pass_call_line);
        }
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_)
        | AttemptOutcome::Panicked(_)
        | AttemptOutcome::Failed { .. } => {
            panic!("Expected UnexpectedPass")
        }
    }
}

#[test]
fn not_yet_proven_and_unexpected_pass_round_trip_json_and_map_positions() {
    let not_yet_proven = AttemptOutcome::NotYetProven(Box::new(ExpectedFailure {
        step: RecordedStepPosition::Primary,
        failure: ExpectationFailure {
            matcher: equality_matcher_id(),
            polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
            expected: "1000".to_owned(),
            received: "500".to_owned(),
        },
        location: AssertionLocation {
            position: SourcePosition {
                file: "tests/example.rs".into(),
                line: 10,
                column: 5,
            },
            call_site: StepCallSite::Called(SourcePosition {
                file: "tests/example.rs".into(),
                line: 40,
                column: 9,
            }),
        },
        because: None,
    }));

    let encoded_nyp = serde_json::to_value(&not_yet_proven).expect("NotYetProven encodes to JSON");
    assert_eq!(
        encoded_nyp.get("kind"),
        Some(&serde_json::json!("not_yet_proven"))
    );
    let decoded_nyp: AttemptOutcome =
        serde_json::from_value(encoded_nyp).expect("NotYetProven decodes from JSON");
    assert_eq!(decoded_nyp, not_yet_proven);

    let mapped_nyp = decoded_nyp.map_position(|pos| format!("{pos}"));
    assert_eq!(
        mapped_nyp,
        AttemptOutcome::NotYetProven(Box::new(ExpectedFailure {
            step: RecordedStepPosition::Primary,
            failure: ExpectationFailure {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "500".to_owned(),
            },
            location: AssertionLocation {
                position: "tests/example.rs:10:5".to_owned(),
                call_site: StepCallSite::Called("tests/example.rs:40:9".to_owned()),
            },
            because: None,
        }))
    );

    let unexpected_pass = AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
        step: RecordedStepPosition::Primary,
        assertion: UnexpectedPassAssertion {
            matcher: equality_matcher_id(),
            polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
            expected: "1000".to_owned(),
            received: "1000".to_owned(),
        },
        location: AssertionLocation {
            position: SourcePosition {
                file: "tests/example.rs".into(),
                line: 22,
                column: 17,
            },
            call_site: StepCallSite::InStep,
        },
        because: None,
    }));

    let encoded_up =
        serde_json::to_value(&unexpected_pass).expect("UnexpectedPass encodes to JSON");
    assert_eq!(
        encoded_up.get("kind"),
        Some(&serde_json::json!("unexpected_pass"))
    );
    let decoded_up: AttemptOutcome =
        serde_json::from_value(encoded_up).expect("UnexpectedPass decodes from JSON");
    assert_eq!(decoded_up, unexpected_pass);

    let mapped_up = decoded_up.map_position(|pos| format!("{pos}"));
    assert_eq!(
        mapped_up,
        AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
            step: RecordedStepPosition::Primary,
            assertion: UnexpectedPassAssertion {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "1000".to_owned(),
            },
            location: AssertionLocation {
                position: "tests/example.rs:22:17".to_owned(),
                call_site: StepCallSite::InStep,
            },
            because: None,
        }))
    );
}
