use given_when_then::expectation::ExpectationFailure;

use super::{fixtures::*, *};

#[test]
fn a_failed_case_is_listed_before_the_cases_with_its_path_failed_step_and_panic() {
    let html = render(&report_with_a_failed_passed_and_not_run_case());

    let problems_at = html
        .find("<section class=\"problems\">")
        .expect("The failed case is listed");
    let cases_at = html
        .find("<section class=\"feature\">")
        .expect("The cases are listed");
    assert!(
        html.find("<p class=\"result\"")
            .expect("The result line is shown")
            < problems_at
    );
    assert!(problems_at < cases_at);
    let problems = &html[problems_at..cases_at];
    assert!(problems.contains("<h2 id=\"problems\" tabindex=\"-1\">Problems</h2>"));
    assert!(problems.contains("<p class=\"problem-count\">1 failed case</p>"));
    assert!(problems.contains("<div class=\"problem-group\">"));
    assert!(problems.contains(
        "<p class=\"path\">Checkout › Members receive a checkout discount › A member gets a discount at checkout</p>"
    ));
    assert!(problems.contains("<details class=\"problem\" name=\"active-problem\""));
    assert!(!problems.contains("<details class=\"problem\" name=\"active-problem\" open"));
    assert!(problems.contains("<span class=\"problem-title\">Coupon order</span>"));
    assert!(problems.contains("<span class=\"problem-snippet\">expected 1300, got 1200</span>"));
    assert!(
        !problems.contains("Standard order"),
        "A passed case is not a problem"
    );

    let evidence = case_body_for_first_problem(&html);
    assert!(evidence.contains("Subtotal cents 13000 · Expected discount cents 1300"));
    assert!(!evidence.contains("<details class=\"failure-steps\""));
    assert_eq!(evidence.matches("<ol class=\"step-stack\">").count(), 1);
    let [given, when, then] = stack_steps(evidence);
    assert!(given.starts_with("\"passed\">"));
    assert!(when.starts_with("\"passed\">"));
    assert!(then.starts_with("\"failed\">"));

    let failed_step = then
        .find("✕</span><span class=\"visually-hidden\">Failed:</span> <span class=\"step-label\">Then</span> The receipt shows the expected discount</p>")
        .expect("The failed step leads its list item");
    let panic = then
        .find("<pre class=\"panic-message\">expected 1300, got 1200</pre>")
        .expect("The panic message sits inside the failed step");
    let output = then
        .find("<p class=\"output-gap\">nextest kept no output for this test</p>")
        .expect("The test output follows the panic message");
    let rerun = then
        .find("aria-label=\"Copy rerun command\">Copy rerun command</button>")
        .expect("The rerun control is above the test output");
    let source = then
        .find("<details class=\"failure-source\">\n  <summary>Source</summary>")
        .expect("The source frames sit in a closed Source disclosure");
    assert!(failed_step < rerun && rerun < source && source < panic && panic < output);
}

#[test]
fn multiple_failing_examples_in_one_scenario_share_a_problem_group_and_scenario_heading() {
    let failure = |text: &str| {
        AttemptOutcome::Panicked(Box::new(Panic {
            step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
            message: PanicMessage::Text {
                text: text.to_owned(),
            },
            location: checkout_assertion(),
        }))
    };
    let report = one_checkout_report(vec![
        member_discount_rule(vec![
            example_row(
                "coupon_order",
                1300,
                ran_once(
                    "coupon.json",
                    example_case("coupon_order"),
                    failure("coupon mismatch"),
                    Duration::from_millis(4),
                    "1970-01-01T00:00:12Z",
                ),
                steps_of("A cart", "The member pays", "The coupon discount applies"),
            ),
            example_row(
                "large_order",
                2500,
                ran_once(
                    "large.json",
                    example_case("large_order"),
                    failure("large order mismatch"),
                    Duration::from_millis(4),
                    "1970-01-01T00:00:13Z",
                ),
                steps_of(
                    "A big cart",
                    "The member pays",
                    "The large discount applies",
                ),
            ),
        ]),
        empty_order_case(ran_once(
            "empty.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            failure("empty order failed"),
            Duration::from_millis(2),
            "1970-01-01T00:00:14Z",
        )),
    ]);

    let html = render(&report);
    let problems = problems_section(&html);
    let groups: Vec<&str> = problems
        .split("<div class=\"problem-group\">")
        .skip(1)
        .collect();
    assert_eq!(groups.len(), 2);

    let [examples_group, single_group] = groups.as_slice() else {
        panic!("Expected two problem groups");
    };
    assert!(
        examples_group
            .contains("<p class=\"path\">Checkout › Members receive a checkout discount</p>")
    );
    assert!(examples_group.contains("<details class=\"problem-scenario\">"));
    assert!(
        examples_group
            .contains("<h3 class=\"problem-group-heading\">A member gets a discount at checkout")
    );
    assert!(examples_group.contains("2 failures</span></h3>"));
    assert_eq!(
        examples_group
            .matches("<details class=\"problem\" name=\"active-problem\"")
            .count(),
        2
    );
    assert!(examples_group.contains("<span class=\"problem-title\">Coupon order</span>"));
    assert!(examples_group.contains("<span class=\"problem-title\">Large order</span>"));

    assert!(single_group.contains("<p class=\"path\">Checkout</p>"));
    assert!(
        single_group
            .contains("<span class=\"problem-title\">An empty order has no discount</span>")
    );
    assert!(!single_group.contains("problem-group-heading"));
    assert_eq!(
        single_group
            .matches("<details class=\"problem\" name=\"active-problem\"")
            .count(),
        1
    );
}

#[test]
fn compact_problem_summaries_cover_expectations_assertions_plain_panics_and_incomplete_cases() {
    let long_expected = "x".repeat(60);
    let long_received = "y".repeat(60);
    let long_plain = "z".repeat(120);
    let report = one_checkout_report(vec![
        failed_case_at(
            "single_expectation",
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Expectation(ExpectationFailure {
                    matcher: equality_matcher_id(),
                    polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                    expected: "1300".to_owned(),
                    received: "1200".to_owned(),
                }),
                location: checkout_assertion(),
            })),
            TestOutput::NotKept,
        ),
        failed_case_at(
            "multiline_expectation",
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Expectation(ExpectationFailure {
                    matcher: equality_matcher_id(),
                    polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
                    expected: format!("same\n{long_expected}"),
                    received: format!("same\n{long_received}"),
                }),
                location: checkout_assertion(),
            })),
            TestOutput::NotKept,
        ),
        failed_case_at(
            "assertion_failure",
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Text {
                    text: "assertion `left == right` failed\n  left: 1000\n right: 999".to_owned(),
                },
                location: checkout_assertion(),
            })),
            TestOutput::NotKept,
        ),
        failed_case_at(
            "plain_multiline",
            AttemptOutcome::Panicked(Box::new(Panic {
                step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                message: PanicMessage::Text {
                    text: format!("\n  {long_plain}\nsecond line"),
                },
                location: checkout_assertion(),
            })),
            TestOutput::NotKept,
        ),
        empty_order_case(CaseOutcome::Incomplete {
            reason: IncompleteReason::MissingResult,
            attempts: Vec::new(),
            output: cargo_incomplete_output(),
        }),
    ]);

    let html = render(&report);
    let problems = problems_section(&html);

    assert!(problems.contains(
        "<span class=\"problem-snippet\"><span class=\"snippet-part\">Expected <code class=\"snippet-expected\">1300</code></span> <span class=\"snippet-part\">· Received <code class=\"snippet-received\">1200</code></span></span>"
    ));
    let expected_trunc = format!("{}…", "x".repeat(48));
    let received_trunc = format!("{}…", "y".repeat(48));
    assert!(problems.contains(&format!(
        "<span class=\"problem-snippet\"><span class=\"snippet-part\">Expected <code class=\"snippet-expected\">{expected_trunc}</code></span> <span class=\"snippet-part\">· Received <code class=\"snippet-received\">{received_trunc}</code></span></span>"
    )));
    assert!(problems.contains(
        "<span class=\"problem-snippet\"><span class=\"snippet-part\">left <code class=\"snippet-value\">1000</code></span> <span class=\"snippet-part\">· right <code class=\"snippet-value\">999</code></span></span>"
    ));
    let plain_trunc = format!("{}…", "z".repeat(100));
    assert!(problems.contains(&format!(
        "<span class=\"problem-snippet\">{plain_trunc}</span>"
    )));
    assert!(problems.contains("<span class=\"problem-snippet\">No result was saved</span>"));
}
