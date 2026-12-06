use given_when_then::expectation::ExpectationFailure;

use super::{fixtures::*, *};

fn render_failure(failure: ExpectationFailure) -> String {
    render(&one_checkout_report(vec![failed_case_at(
        "checkout_receipt",
        AttemptOutcome::Panicked(Box::new(Panic {
            step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
            message: PanicMessage::Expectation(failure),
            location: checkout_assertion(),
        })),
        TestOutput::NotKept,
    )]))
}

#[test]
fn a_single_line_expectation_labels_expected_and_received_and_escapes_both() {
    let html = render_failure(ExpectationFailure {
        matcher: equality_matcher_id(),
        polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
        expected: "<1001>".to_owned(),
        received: "1000 & cents".to_owned(),
    });
    let problem = cases_section(&html);

    assert!(problem.contains("expect(received).to_equal(expected)"));
    assert!(problem.contains("<dl class=\"comparison-values word-diff\">"));
    assert!(problem.contains(
        "<div class=\"expected\"><dt>Expected</dt><dd><pre><mark>&#60;1001&#62;</mark></pre></dd></div>"
    ));
    assert!(problem.contains(
        "<div class=\"received\"><dt>Received</dt><dd><pre><mark>1000</mark><mark> </mark><mark>&#38;</mark><mark> </mark><mark>cents</mark></pre></dd></div>"
    ));
    assert!(!problem.contains("diff-legend"));
}

#[test]
fn either_multiline_value_gets_expected_received_and_unchanged_diff_lines() {
    for (expected, received, shown) in [
        (
            "same\nold\nlast",
            "same\nnew\nlast",
            vec![
                ("unchanged", " ", "same"),
                ("expected", "-", "old"),
                ("received", "+", "new"),
                ("unchanged", " ", "last"),
            ],
        ),
        (
            "old",
            "new\nline",
            vec![
                ("expected", "-", "old"),
                ("received", "+", "new"),
                ("received", "+", "line"),
            ],
        ),
        (
            "old\nline",
            "new",
            vec![
                ("expected", "-", "old"),
                ("expected", "-", "line"),
                ("received", "+", "new"),
            ],
        ),
    ] {
        let html = render_failure(ExpectationFailure {
            matcher: equality_matcher_id(),
            polarity: given_when_then::expectation::AssertionPolarity::Affirmed,
            expected: expected.to_owned(),
            received: received.to_owned(),
        });
        let problem = cases_section(&html);
        assert!(problem.contains("<span class=\"expected\">- Expected</span>"));
        assert!(problem.contains("<span class=\"received\">+ Received</span>"));
        for (kind, sign, text) in shown {
            let line = format!(
                "<span class=\"diff-line {kind}\"><span class=\"diff-sign\">{sign}</span><span class=\"diff-value\">{text}</span></span>\n"
            );
            assert!(problem.contains(&line), "{line}");
        }
    }
}
