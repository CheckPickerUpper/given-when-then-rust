use super::{fixtures::*, *};

const CAPTURE_TEST: &str = "scenario_checkout_dmember_udiscount_example_standard_order";

fn captured_panic(message: PanicMessage, file: &str) -> AttemptOutcome<FramedPosition> {
    AttemptOutcome::Panicked(Box::new(Panic {
        step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
        message,
        location: PanicLocation::At {
            position: FramedPosition::Point(FramedPoint {
                position: SourcePosition {
                    file: file.into(),
                    line: 31,
                    column: 21,
                },
                read_from: format!("/work/shop/{file}").into(),
                frame: CodeFrame::Read {
                    first_line: NonZeroUsize::new(31).expect("31 is not zero"),
                    lines: vec!["                    assert_eq!(discount, expected);".to_owned()],
                },
            }),
            call_site: StepCallSite::InStep,
        },
    }))
}

fn render_capture(message: PanicMessage, output: TestOutput) -> String {
    render_capture_at(message, output, "tests/checkout_scenarios.rs")
}

fn render_capture_at(message: PanicMessage, output: TestOutput, file: &str) -> String {
    render(&one_checkout_report(vec![failed_case_at(
        "checkout_dmember_udiscount_example_standard_order",
        captured_panic(message, file),
        output,
    )]))
}

#[test]
fn a_partial_capture_with_no_prints_keeps_the_other_stream_unknown() {
    for (kept, sentence) in [
        (
            OutputStream::Stdout,
            "The kept standard output contained no test prints. Standard error was unavailable.",
        ),
        (
            OutputStream::Stderr,
            "The kept standard error contained no test prints. Standard output was unavailable.",
        ),
    ] {
        let html = render_capture(
            PanicMessage::Text {
                text: "saved panic".to_owned(),
            },
            TestOutput::OneStream {
                kept,
                text: format!("running 1 test\ntest {CAPTURE_TEST} ... FAILED\n"),
            },
        );
        let problem = cases_section(&html);
        assert!(problem.contains(&format!("<p class=\"output-gap\">{sentence}</p>")));
        assert!(!problem.contains("The test printed nothing."));
        assert!(!problem.contains("class=\"test-output\""));
    }
}

#[test]
fn the_saved_hook_is_removed_when_its_path_has_an_apostrophe_followed_by_a_space() {
    let html = render_capture_at(PanicMessage::Text { text: "saved panic".to_owned() }, TestOutput::Captured {
        stdout: String::new(),
        stderr: "thread 'a worker' (42) panicked at tests/member' receipt.rs:31:21:\nsaved panic\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace".to_owned(),
    }, "tests/member' receipt.rs");
    let problem = cases_section(&html);
    assert!(problem.contains("The test printed nothing."));
    assert!(!problem.contains("class=\"test-output\""));
}

#[test]
fn a_real_libtest_capture_with_no_printed_text_has_one_empty_output_note() {
    let html = render_capture(
        PanicMessage::Text { text: "assertion `left == right` failed\n  left: 1000\n right: 1001".to_owned() },
        TestOutput::Captured {
            stdout: "running 1 test\ntest scenario_checkout_dmember_udiscount_example_standard_order ... FAILED\n\nfailures:\n\nfailures:\n    scenario_checkout_dmember_udiscount_example_standard_order\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 6 filtered out; finished in 0.00s".to_owned(),
            stderr: "thread 'scenario_checkout_dmember_udiscount_example_standard_order' (763489) panicked at tests/checkout_scenarios.rs:31:21:\nassertion `left == right` failed\n  left: 1000\n right: 1001\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace".to_owned(),
        },
    );
    let problem = cases_section(&html);
    assert_eq!(
        problem
            .matches("<p class=\"output-gap\">The test printed nothing.</p>")
            .count(),
        1
    );
    assert!(!problem.contains("class=\"test-output\""));
    assert!(!problem.contains("test result:"));
}

#[test]
fn panic_hook_blocks_for_each_payload_are_not_printed_again() {
    use given_when_then::expectation::ExpectationFailure;
    let failure = ExpectationFailure {
        matcher: equality_matcher_id(),
        polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
        expected: "1001".to_owned(),
        received: "1000".to_owned(),
    };
    let typed_text = failure.to_string();
    for (message, printed) in [
        (PanicMessage::NotText, "Box<dyn Any>".to_owned()),
        (PanicMessage::Expectation(failure), typed_text),
        (
            PanicMessage::Text {
                text: "line one\n".to_owned(),
            },
            "line one\n".to_owned(),
        ),
    ] {
        let html = render_capture(
            message,
            TestOutput::Captured {
                stdout: String::new(),
                stderr: format!(
                    "\nthread 'a worker' panicked at tests/checkout_scenarios.rs:31:21:\n{printed}\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
                ),
            },
        );
        assert!(!cases_section(&html).contains("class=\"test-output\""));
        assert!(cases_section(&html).contains("The test printed nothing."));
    }
}

#[test]
fn output_keeps_other_tests_unmatched_panics_and_text_after_the_current_test_prefix() {
    let html = render_capture(PanicMessage::Text { text: "saved panic".to_owned() }, TestOutput::Captured {
        stdout: format!("\n\nrunning 2 tests\ntest {CAPTURE_TEST} ... receipt printed\n---- {CAPTURE_TEST} stdout ----\n---- another_test stdout ----\ntest another_test ... FAILED\n    another_test\nrunning one test\nfailures: details\n\n"),
        stderr: "thread 'worker' panicked at tests/checkout_scenarios.rs:32:21:\nsaved panic\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\nthread 'worker' panicked at tests/checkout_scenarios.rs:31:21:\nAn unrelated panic\n".to_owned(),
    });
    let problem = cases_section(&html);

    assert!(problem.contains("<pre class=\"test-output\">receipt printed\n---- another_test stdout ----\ntest another_test ... FAILED\n    another_test\nrunning one test\nfailures: details</pre>"));
    assert!(problem.contains("panicked at tests/checkout_scenarios.rs:32:21:"));
    assert!(problem.contains("panicked at tests/checkout_scenarios.rs:31:21:"));
    assert!(problem.contains("An unrelated panic"));
    assert!(
        problem.contains(
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"
        )
    );
}
#[test]
fn a_failed_case_stores_its_output_once_and_a_passing_case_shows_none() {
    let html = render(&one_checkout_report(vec![
        failed_case(
            "checkout_receipt",
            TestOutput::Captured {
                stdout: "receipt discount 2500\n".to_owned(),
                stderr: String::new(),
            },
        ),
        empty_order_case(ran_once(
            "empty.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:10Z",
        )),
    ]));

    let stdout = "<details class=\"output-stream\">\n\
                  <summary>stdout · 1 line</summary>\n\
                  <pre class=\"test-output\">receipt discount 2500</pre>\n</details>";
    assert_eq!(html.matches(stdout).count(), 1);
    assert!(!html.contains("Standard error"));
    assert!(!html.contains("nextest kept no output for this test"));
    assert_eq!(html.matches("class=\"test-output").count(), 1);
}

#[test]
fn a_failed_case_without_output_says_why_in_one_sentence_per_reason() {
    let junit = "/runs/run-1/junit.xml";
    let html = render(&one_checkout_report(vec![
        failed_case(
            "printed_nothing",
            TestOutput::Captured {
                stdout: String::new(),
                stderr: String::new(),
            },
        ),
        failed_case("not_kept", TestOutput::NotKept),
        failed_case(
            "one_stream",
            TestOutput::OneStream {
                kept: OutputStream::Stderr,
                text: "total panicked\n".to_owned(),
            },
        ),
        failed_case(
            "cargo_test",
            TestOutput::NotCaptured {
                reason: OutputGap::CargoTest,
            },
        ),
        failed_case(
            "junit_missing",
            TestOutput::NotCaptured {
                reason: OutputGap::JunitMissing {
                    expected: junit.into(),
                },
            },
        ),
        failed_case(
            "junit_unreadable",
            TestOutput::NotCaptured {
                reason: OutputGap::JunitUnreadable {
                    path: junit.into(),
                    message: "unexpected end of file".to_owned(),
                },
            },
        ),
        failed_case(
            "not_in_junit",
            TestOutput::NotCaptured {
                reason: OutputGap::NotInJunit { path: junit.into() },
            },
        ),
    ]));

    for sentence in [
        "The test printed nothing.".to_owned(),
        "nextest kept no output for this test".to_owned(),
        "Standard output was unavailable.".to_owned(),
        "cargo test gives the report no test output; run with nextest to keep it".to_owned(),
        format!(
            "nextest wrote no JUnit report at {junit}; a JUnit path in the repository’s nextest profile takes the place of this run’s"
        ),
        format!("The JUnit report {junit} could not be read: unexpected end of file"),
        format!("The JUnit report {junit} has no entry for this test"),
    ] {
        assert_eq!(
            html.matches(&format!("<p class=\"output-gap\">{sentence}</p>"))
                .count(),
            1,
            "{sentence}"
        );
    }
    assert_eq!(
        html.matches(
            "<details class=\"output-stream\">\n\
             <summary>stderr · 1 line</summary>\n\
             <pre class=\"test-output\">total panicked</pre>\n\
             </details>\n\
             <p class=\"output-gap\">Standard output was unavailable.</p>"
        )
        .count(),
        1
    );
}

#[test]
fn printed_output_escapes_markup_keeps_ansi_and_marks_only_whole_plain_log_levels() {
    let html = render(&one_checkout_report(vec![failed_case("checkout_receipt", TestOutput::Captured {
            stdout: "<receipt> & tax\n\x1b[31mred ERROR\x1b[0m\n\x1b[7mreverse\x1b[0m\n\x1b[97mbright white\x1b[0m\nERROR: failed\nWARN retry\nERRORS ERROR_code préERROR".to_owned(),
        stderr: String::new(),
    })]));
    let problem = cases_section(&html);

    assert!(problem.contains("&lt;receipt&gt; &amp; tax"));
    assert!(problem.contains("<span style='color:var(--report-ansi-red,#a00)'>red ERROR</span>"));
    assert!(problem.contains("<span style='color:var(--report-ansi-black,#000);background:var(--report-ansi-bright-white,#fff)'>reverse</span>"));
    assert!(
        problem.contains(
            "<span style='color:var(--report-ansi-bright-white,#fff)'>bright white</span>"
        )
    );
    assert!(
        problem.contains(
            "<b><span style='color:var(--report-ansi-red,#a00)'>ERROR</span></b>: failed"
        )
    );
    assert!(
        problem.contains(
            "<b><span style='color:var(--report-ansi-yellow,#a60)'>WARN</span></b> retry"
        )
    );
    assert!(problem.contains("ERRORS ERROR_code préERROR</pre>"));
}

#[test]
fn output_with_an_invalid_ansi_colour_stays_readable_with_the_conversion_reason() {
    let html = render(&one_checkout_report(vec![failed_case(
        "checkout_receipt",
        TestOutput::Captured {
            stdout: "\x1b[38;5;999m<receipt> & tax".to_owned(),
            stderr: String::new(),
        },
    )]));
    let problem = cases_section(&html);

    assert!(problem.contains("\x1b[38;5;999m&#60;receipt&#62; &#38; tax</pre>"));
    assert!(problem.contains("<p class=\"output-gap\">Could not colour this output:"));
}
