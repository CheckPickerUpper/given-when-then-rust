use super::{fixtures::*, *};
#[test]
fn a_failed_then_step_places_evidence_directly_under_the_failed_step_in_the_step_stack() {
    let html = render(&one_checkout_report(vec![failed_case(
        "checkout_receipt",
        TestOutput::Captured {
            stdout: "receipt discount 2500\n".to_owned(),
            stderr: String::new(),
        },
    )]));

    assert!(!html.contains("<details class=\"failure-steps\""));
    let cases = cases_section(&html);
    assert_eq!(cases.matches("<ol class=\"step-stack\">").count(), 1);
    let [given, when, then] = stack_steps(cases);
    assert!(given.starts_with("\"passed\">"));
    assert!(given.contains(
        "✓</span><span class=\"visually-hidden\">Passed:</span> <span class=\"step-label\">Given</span> A cart</p>"
    ));
    assert!(!given.contains("<pre class=\"panic-message\">"));
    assert!(when.starts_with("\"passed\">"));
    assert!(when.contains("<span class=\"step-label\">When</span> The member checks out</p>"));
    assert!(!when.contains("<pre class=\"panic-message\">"));

    assert!(then.starts_with("\"failed\">"));
    let failed_step = then
        .find("✕</span><span class=\"visually-hidden\">Failed:</span> <span class=\"step-label\">Then</span> The receipt shows the total</p>")
        .expect("The failed step leads its list item");
    let evidence = then
        .find("<div class=\"step-evidence\">")
        .expect("Failure evidence sits directly inside the failed step item");
    let attempt = then
        .find("Failing attempt 1 of 1")
        .expect("The final failure is numbered");
    let position = then
        .find("<p class=\"failure-position-file\"><code>tests/checkout_scenarios.rs:31</code></p>")
        .expect("The recorded source position is visible before opening Source");
    let message = then
        .find("<pre class=\"panic-message\">expected 1000, got 999</pre>")
        .expect("The panic message follows the failed step");
    let output = then
        .find("<pre class=\"test-output\">receipt discount 2500</pre>")
        .expect("The test output follows the panic message");
    let rerun = then
        .find("aria-label=\"Copy rerun command\">Copy rerun command</button>")
        .expect("The rerun button is available before the test output");
    let source = then
        .find("<details class=\"failure-source\">\n  <summary>Source</summary>")
        .expect("The source frames sit inside a collapsed Source disclosure");
    let frame = then
        .find("<p class=\"frame-file\"><code>tests/checkout_scenarios.rs:31:17</code></p>")
        .expect("The Source disclosure holds the lines around the panic");
    let marked = then
        .find("<span class=\"giallo-l\" style=")
        .expect("The panic line is marked");
    assert!(
        attempt < failed_step
            && failed_step < evidence
            && evidence < position
            && position < rerun
            && rerun < source
            && source < frame
            && frame < marked
            && marked < message
            && message < output
    );
}

#[test]
fn the_steps_after_a_failed_when_step_read_not_reached() {
    let html = render(&one_checkout_report(vec![failed_case_at(
        "checkout_receipt",
        panicked_at(StepPhase::When, checkout_assertion()),
        TestOutput::NotKept,
    )]));

    assert!(!html.contains("<details class=\"failure-steps\""));
    let section = case_body_for_first_problem(&html);
    let [given, when, then] = stack_steps(section);
    assert!(given.starts_with("\"passed\">"));
    assert!(!given.contains("<pre class=\"panic-message\">"));
    assert!(when.starts_with("\"failed\">"));
    assert!(when.contains(
        "✕</span><span class=\"visually-hidden\">Failed:</span> <span class=\"step-label\">When</span> The member checks out</p>"
    ));
    let evidence = when
        .find("<div class=\"step-evidence\">")
        .expect("Evidence sits directly inside the failed When step");
    let message = when
        .find("<pre class=\"panic-message\">")
        .expect("The panic message sits inside the failed When step");
    let rerun = when
        .find("aria-label=\"Copy rerun command\">Copy rerun command</button>")
        .expect("The rerun button sits inside the failed When step");
    let source = when
        .find("<details class=\"failure-source\">\n  <summary>Source</summary>")
        .expect("The source disclosure sits inside the failed When step");
    assert!(evidence < rerun && rerun < source && source < message);
    assert_eq!(
        then,
        "\"not-reached\"><p class=\"step-line\"><span class=\"step-label\">Then</span> The receipt shows the total <span class=\"not-reached\">Not reached</span></p></li>\n"
    );
}

#[test]
fn each_step_of_a_case_that_passed_did_not_run_or_has_no_result_carries_that_mark() {
    let marks = |outcome| {
        let html = render(&one_checkout_report(vec![empty_order_case(outcome)]));
        stack_steps(cases_section(&html)).map(|step| {
            let (state, rest) = step.split_once('>').expect("The step has its state");
            let mark = rest
                .split_once("<span class=\"step-mark\" aria-hidden=\"true\">")
                .and_then(|(_, mark)| mark.split_once('<'))
                .map(|(mark, _)| mark.to_owned());
            (state.to_owned(), mark)
        })
    };
    let every = |state: &str, mark: &str| {
        let step = (format!("\"{state}\""), Some(mark.to_owned()));
        [step.clone(), step.clone(), step]
    };

    assert_eq!(
        marks(ran_once(
            "empty.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:10Z",
        )),
        every("passed", "✓")
    );
    assert_eq!(
        marks(CaseOutcome::NotRun {
            exclusion: Exclusion::Ignored
        }),
        every("not-run", "○")
    );
    assert_eq!(
        marks(CaseOutcome::Incomplete {
            reason: IncompleteReason::MissingResult,
            attempts: Vec::new(),
            output: cargo_incomplete_output(),
        }),
        every("no-result", "?")
    );
}
