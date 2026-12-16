use given_when_then::expectation::{ExpectationFailure, UnexpectedPassAssertion};
use given_when_then::panic_location::AssertionLocation;
use given_when_then::scenario_run::{ExpectedFailure, UnexpectedPass, UnexpectedPassFailure};

use super::{fixtures::*, *};

fn checkout_assertion_location(
    call_site: StepCallSite<FramedPosition>,
) -> AssertionLocation<FramedPosition> {
    AssertionLocation {
        position: FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/checkout_scenarios.rs".into(),
                line: 31,
                column: 17,
            },
            read_from: "/work/shop/tests/checkout_scenarios.rs".into(),
            frame: lines_from_28(&[
                "        then!(\"The receipt shows the expected discount\", {",
                "            let discount = checkout_discount(case.subtotal_cents);",
                "            // The discount is rounded down to the cent.",
                "            expect(discount).failing().to_equal(case.expected_discount_cents);",
                "        });",
                "    });",
                "}",
            ]),
        }),
        call_site,
    }
}

fn helper_call_site() -> StepCallSite<FramedPosition> {
    StepCallSite::Called(FramedPosition::Point(FramedPoint {
        position: SourcePosition {
            file: "tests/checkout_steps.rs".into(),
            line: 14,
            column: 9,
        },
        read_from: "/work/shop/tests/checkout_steps.rs".into(),
        frame: CodeFrame::Read {
            first_line: NonZeroUsize::new(14).expect("14 is not zero"),
            lines: vec!["        assert_discount(discount, expected);".to_owned()],
        },
    }))
}

fn not_yet_proven_outcome(
    expected: &str,
    received: &str,
    call_site: StepCallSite<FramedPosition>,
) -> AttemptOutcome<FramedPosition> {
    AttemptOutcome::NotYetProven(Box::new(ExpectedFailure {
        step: RecordedStepPosition::Primary,
        failure: ExpectationFailure {
            matcher: equality_matcher_id(),
            polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
            expected: expected.to_owned(),
            received: received.to_owned(),
        },
        location: checkout_assertion_location(call_site),
        because: None,
    }))
}

fn unexpected_pass_outcome(
    expected: &str,
    received: &str,
    call_site: StepCallSite<FramedPosition>,
) -> AttemptOutcome<FramedPosition> {
    AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
        step: RecordedStepPosition::Primary,
        assertion: UnexpectedPassAssertion {
            matcher: equality_matcher_id(),
            polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
            expected: expected.to_owned(),
            received: received.to_owned(),
        },
        location: checkout_assertion_location(call_site),
        because: None,
    }))
}

#[test]
fn not_yet_proven_stays_out_of_problems_keeps_groups_folded_and_shows_diff_source_and_steps() {
    let report = one_checkout_report(vec![
        empty_order_case(CaseOutcome::Ran {
            attempts: captured_attempts(attempt(
                    "not-yet-proven.json",
                    ScenarioCase::Single {
                        behavior: "checkout.empty_order".to_owned(),
                    },
                    not_yet_proven_outcome("1000", "900", helper_call_site()),
                    Duration::from_millis(6),
                    "1970-01-01T00:00:10Z",
                ), Vec::new(), TestOutput::Captured {
                stdout: "running 1 test\ntest scenario_checkout_dempty_uorder ... ok\ncomputed discount: 900\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n".to_owned(),
                stderr: String::new(),
            }),
        }),
        FeatureSection::Scenario {
            scenario: single_scenario(
                "checkout.passed",
                "A standard order passes",
                "scenario_checkout_dpassed",
                ran_once(
                    "passed.json",
                    ScenarioCase::Single {
                        behavior: "checkout.passed".to_owned(),
                    },
                    AttemptOutcome::Passed,
                    Duration::from_millis(2),
                    "1970-01-01T00:00:11Z",
                ),
            ),
        },
    ]);

    assert_eq!(verdict_text(&report), "2 cases: 1 not yet proven, 1 passed");

    let html = render(&report);
    assert!(html.contains("<p class=\"result\" data-status=\"Not yet proven\">"));
    assert!(html.contains("1 not yet proven · 1 passed</p>"));
    assert_eq!(count_button_statuses(&html), ["Not yet proven", "Passed"]);
    assert!(html.contains("1 not yet proven</button>"));
    assert!(
        !html.contains("<section class=\"problems\">"),
        "NotYetProven is not a problem"
    );

    let cases = cases_section(&html);
    assert!(cases.contains(
        "<details class=\"group\">\n      <summary><h3>Checkout<span class=\"group-counts\"> · 1 not yet proven · 1 passed</span></h3></summary>"
    ));
    assert!(cases.contains("<details class=\"case\" data-status=\"Not yet proven\""));
    assert!(cases.contains("<span class=\"problem-snippet\">Expected 1000 · Received 900</span>"));

    assert!(!html.contains("<details class=\"failure-steps\""));
    let [given, when, then] = stack_steps(cases);
    assert!(given.starts_with("\"passed\">"));
    assert!(when.starts_with("\"passed\">"));
    assert!(then.starts_with("\"not-yet-proven\">"));

    let step = then
        .find("◇</span><span class=\"visually-hidden\">Not yet proven:</span> <span class=\"step-label\">Then</span> The receipt shows the total</p>")
        .expect("The Then step leads its list item");
    let expectation = then
        .find("<code>expect(received).failing().to_equal(expected)</code>")
        .expect("The expectation call names .failing()");
    let expected_val = then
        .find(
            "<div class=\"expected\"><dt>Expected</dt><dd><pre><mark>1000</mark></pre></dd></div>",
        )
        .expect("Expected value is shown");
    let received_val = then
        .find("<div class=\"received\"><dt>Received</dt><dd><pre><mark>900</mark></pre></dd></div>")
        .expect("Received value is shown");
    let output = then
        .find("<pre class=\"test-output\">computed discount: 900</pre>")
        .expect("Test prints are preserved while harness lines are stripped");
    let rerun = then
        .find("aria-label=\"Copy rerun command\">Copy rerun command</button>")
        .expect("Copy rerun command is shown");
    let source = then
        .find("<details class=\"failure-source\">\n  <summary>Source</summary>")
        .expect("Source disclosure is collapsed");
    let caller = then
        .find("<code>Called from tests/checkout_steps.rs:14:9</code>")
        .expect("Helper call site frame is rendered");
    assert!(
        step < rerun
            && rerun < source
            && source < caller
            && caller < expectation
            && expectation < expected_val
            && expected_val < received_val
            && received_val < output
    );
    assert_eq!(then.matches("class=\"giallo-caret\"").count(), 2);
    assert!(html.contains(
        "[data-status=\"Not yet proven\"] { --status: var(--warn); --status-bg: var(--caution-bg); }"
    ));
    assert!(then.contains("style=\"background-color:var(--status-bg, var(--error-bg))\""));
}

#[test]
fn multiline_not_yet_proven_uses_scannable_row_note_and_line_diff() {
    let report = one_checkout_report(vec![empty_order_case(ran_once(
        "multiline.json",
        ScenarioCase::Single {
            behavior: "checkout.empty_order".to_owned(),
        },
        not_yet_proven_outcome(
            "line 1\nexpected 2",
            "line 1\nactual 2",
            StepCallSite::InStep,
        ),
        Duration::from_millis(5),
        "1970-01-01T00:00:10Z",
    ))]);

    let html = render(&report);
    let cases = cases_section(&html);
    assert!(cases.contains("<span class=\"problem-snippet\">Expected to fail</span>"));
    assert!(cases.contains("<span class=\"diff-line expected\"><span class=\"diff-sign\">-</span><span class=\"diff-value\">expected 2</span>"));
    assert!(cases.contains("<span class=\"diff-line received\"><span class=\"diff-sign\">+</span><span class=\"diff-value\">actual 2</span>"));
    assert!(cases.contains("<p class=\"output-gap\">nextest kept no output for this test</p>"));
}

fn unexpected_pass_report_with_captured_stderr() -> RunReport {
    let behavior = "checkout.empty_order";
    let printed_failure = UnexpectedPassFailure {
        case: ScenarioCase::Single {
            behavior: behavior.to_owned(),
        },
        unexpected_pass: UnexpectedPass {
            step: RecordedStepPosition::Primary,
            assertion: UnexpectedPassAssertion {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "1000".to_owned(),
            },
            location: AssertionLocation {
                position: SourcePosition {
                    file: "tests/checkout_scenarios.rs".into(),
                    line: 31,
                    column: 17,
                },
                call_site: StepCallSite::InStep,
            },
            because: None,
        },
    };
    one_checkout_report(vec![
        empty_order_case(CaseOutcome::Ran {
            attempts: captured_attempts(
                attempt(
                    "unexpected-pass.json",
                    ScenarioCase::Single {
                        behavior: behavior.to_owned(),
                    },
                    unexpected_pass_outcome("1000", "1000", helper_call_site()),
                    Duration::from_millis(4),
                    "1970-01-01T00:00:10Z",
                ),
                Vec::new(),
                TestOutput::Captured {
                    stdout: "running 1 test\ntest scenario_checkout_dempty_uorder ... FAILED\n"
                        .to_owned(),
                    stderr: format!("user diagnostic line\n{printed_failure}\n"),
                },
            ),
        }),
        FeatureSection::Scenario {
            scenario: single_scenario(
                "checkout.passed",
                "A standard order passes",
                "scenario_checkout_dpassed",
                ran_once(
                    "passed.json",
                    ScenarioCase::Single {
                        behavior: "checkout.passed".to_owned(),
                    },
                    AttemptOutcome::Passed,
                    Duration::from_millis(2),
                    "1970-01-01T00:00:11Z",
                ),
            ),
        },
    ])
}

#[test]
fn unexpected_pass_lists_in_problems_strips_duplicate_stderr_and_renders_source_and_steps() {
    let report = unexpected_pass_report_with_captured_stderr();

    assert_eq!(
        verdict_text(&report),
        "2 cases: 1 unexpected pass, 1 passed"
    );

    let html = render(&report);
    assert!(html.contains("<p class=\"result\" data-status=\"Unexpected pass\">"));
    assert!(html.contains("1 unexpected pass · 1 passed</p>"));
    assert_eq!(count_button_statuses(&html), ["Unexpected pass", "Passed"]);
    assert!(html.contains("1 unexpected pass</button>"));

    let problems = problems_section(&html);
    assert!(problems.contains("<p class=\"problem-count\">1 unexpected pass</p>"));
    assert!(problems.contains(
        "<details class=\"problem\" name=\"active-problem\" data-status=\"Unexpected pass\""
    ));
    assert!(problems.contains(
        "<span class=\"problem-snippet\">Passed unexpectedly — remove <code>.failing()</code> · Matched <code class=\"snippet-value\">1000</code></span>"
    ));

    assert!(!html.contains("<details class=\"failure-steps\""));
    let [given, when, then] = stack_steps(case_body_for_first_problem(&html));
    assert!(given.starts_with("\"passed\">"));
    assert!(when.starts_with("\"passed\">"));
    assert!(then.starts_with("\"unexpected-pass\">"));

    let step = then
        .find("!</span><span class=\"visually-hidden\">Unexpected pass:</span> <span class=\"step-label\">Then</span> The receipt shows the total</p>")
        .expect("The Then step leads its list item");
    let message = then
        .find("<code>expect(received).failing().to_equal(expected)</code> passed unexpectedly. Remove <code>.failing()</code> if this behavior is now implemented.")
        .expect("The unexpected pass message names .failing() and prompts removal");
    let expected_val = then
        .find("<div><dt>Expected</dt><dd><pre>1000</pre></dd></div>")
        .expect("Expected value is shown");
    let received_val = then
        .find("<div><dt>Received</dt><dd><pre>1000</pre></dd></div>")
        .expect("Received value is shown");
    let user_stderr = then
        .find("<pre class=\"test-output\">user diagnostic line</pre>")
        .expect("User stderr is kept while the duplicate unexpected-pass block is stripped");
    assert!(!then.contains("scenario `checkout.empty_order` unexpectedly passed"));
    let rerun = then
        .find("aria-label=\"Copy rerun command\">Copy rerun command</button>")
        .expect("Copy rerun command is present");
    let source = then
        .find("<details class=\"failure-source\">\n  <summary>Source</summary>")
        .expect("Source disclosure is collapsed");
    let caller = then
        .find("<code>Called from tests/checkout_steps.rs:14:9</code>")
        .expect("Helper call site frame is rendered");
    assert!(
        step < rerun
            && rerun < source
            && source < caller
            && caller < message
            && message < expected_val
            && expected_val < received_val
            && received_val < user_stderr
    );

    let cases = cases_section(&html);
    assert!(cases.contains(
        "<details class=\"group\" open>\n      <summary><h3>Checkout<span class=\"group-counts\"> · 1 unexpected pass · 1 passed</span></h3></summary>"
    ));
    assert!(cases.contains(
        "<span class=\"problem-snippet\">Passed unexpectedly — remove <code>.failing()</code>"
    ));
}

#[test]
fn plural_and_mixed_unexpected_pass_counts_and_retried_attempt_lines_render_cleanly() {
    let report = one_checkout_report(vec![
        failed_case_at(
            "unexpected_a",
            unexpected_pass_outcome("line 1\nline 2", "line 1\nline 2", StepCallSite::InStep),
            TestOutput::NotKept,
        ),
        failed_case_at(
            "unexpected_b",
            unexpected_pass_outcome("42", "42", StepCallSite::InStep),
            TestOutput::NotKept,
        ),
    ]);

    assert_eq!(verdict_text(&report), "2 cases: 2 unexpected passes");
    let html = render(&report);
    assert!(html.contains("2 unexpected passes</button>"));
    assert!(html.contains("2 unexpected passes</p>"));
    let problems = problems_section(&html);
    assert!(problems.contains("<p class=\"problem-count\">2 unexpected passes</p>"));
    assert!(problems.contains(
        "<span class=\"problem-snippet\">Passed unexpectedly — remove <code>.failing()</code></span>"
    ));

    let mixed = one_checkout_report(vec![
        failed_case("failed_one", TestOutput::NotKept),
        failed_case_at(
            "unexpected_one",
            unexpected_pass_outcome("42", "42", StepCallSite::InStep),
            TestOutput::NotKept,
        ),
        empty_order_case(CaseOutcome::Incomplete {
            reason: IncompleteReason::MissingResult,
            attempts: Vec::new(),
            output: cargo_incomplete_output(),
        }),
    ]);
    let mixed_html = render(&mixed);
    assert!(problems_section(&mixed_html).contains("<p class=\"problem-count\">3 problems</p>"));

    let retried_html = render(&one_checkout_report(vec![empty_order_case(
        CaseOutcome::Ran {
            attempts: captured_attempts(
                attempt(
                    "attempt-2.json",
                    ScenarioCase::Single {
                        behavior: "checkout.empty_order".to_owned(),
                    },
                    unexpected_pass_outcome("10", "10", StepCallSite::InStep),
                    Duration::from_millis(3),
                    "1970-01-01T00:00:11Z",
                ),
                vec![attempt(
                    "attempt-1.json",
                    ScenarioCase::Single {
                        behavior: "checkout.empty_order".to_owned(),
                    },
                    not_yet_proven_outcome("10", "9", StepCallSite::InStep),
                    Duration::from_millis(4),
                    "1970-01-01T00:00:10Z",
                )],
                TestOutput::NotKept,
            ),
        },
    )]));
    let cases = cases_section(&retried_html);
    assert!(cases.contains("Not yet proven at Then</span>"));
    assert!(cases.contains("Unexpected pass at Then</span>"));
}

#[test]
fn example_unexpected_pass_strips_its_duplicate_stderr_block_and_keeps_user_prints() {
    let printed_failure = UnexpectedPassFailure {
        case: ScenarioCase::Example {
            behavior: "checkout.member_discount".to_owned(),
            key: "standard_order".to_owned(),
        },
        unexpected_pass: UnexpectedPass {
            step: RecordedStepPosition::Primary,
            assertion: UnexpectedPassAssertion {
                matcher: equality_matcher_id(),
                polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                expected: "1000".to_owned(),
                received: "1000".to_owned(),
            },
            location: AssertionLocation {
                position: SourcePosition {
                    file: "tests/checkout_scenarios.rs".into(),
                    line: 31,
                    column: 17,
                },
                call_site: StepCallSite::InStep,
            },
            because: None,
        },
    };
    let report = one_checkout_report(vec![member_discount_rule(vec![example_row(
        "standard_order",
        1000,
        CaseOutcome::Ran {
            attempts: captured_attempts(
                attempt(
                    "standard-unexpected-pass.json",
                    ScenarioCase::Example {
                        behavior: "checkout.member_discount".to_owned(),
                        key: "standard_order".to_owned(),
                    },
                    unexpected_pass_outcome("1000", "1000", StepCallSite::InStep),
                    Duration::from_millis(3),
                    "1970-01-01T00:00:10Z",
                ),
                Vec::new(),
                TestOutput::Captured {
                    stdout: String::new(),
                    stderr: format!("example stderr line\n{printed_failure}\n"),
                },
            ),
        },
        steps_of("A cart", "The member checks out", "The discount is 1000"),
    )])]);

    let html = render(&report);
    let evidence = case_body_for_first_problem(&html);
    assert!(evidence.contains("<pre class=\"test-output\">example stderr line</pre>"));
    assert!(!evidence.contains(
        "scenario `checkout.member_discount` (example `standard_order`) unexpectedly passed"
    ));
}
