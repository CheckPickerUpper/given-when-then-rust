use given_when_then::scenario_run::StepLines;

use super::{fixtures::*, *};

fn helper_location(call_site: StepCallSite<FramedPosition>) -> PanicLocation<FramedPosition> {
    PanicLocation::At {
        position: FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "src/discounts.rs".into(),
                line: 7,
                column: 5,
            },
            read_from: "/work/shop/src/discounts.rs".into(),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::new(6).expect("6 is not zero"),
                lines: vec![
                    "fn check_discount() {".to_owned(),
                    "    assert_eq!(1000, 1001);".to_owned(),
                    "}".to_owned(),
                ],
            },
        }),
        call_site,
    }
}

#[test]
fn a_helper_panic_shows_the_panic_and_the_step_that_called_it_with_two_carets() {
    let html = render(&report_failing_at(helper_location(StepCallSite::Called(
        FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/checkout_scenarios.rs".into(),
                line: 31,
                column: 2,
            },
            read_from: "/work/shop/tests/checkout_scenarios.rs".into(),
            frame: CodeFrame::Read {
                first_line: NonZeroUsize::new(31).expect("31 is not zero"),
                lines: vec!["\tcheck_discount();".to_owned()],
            },
        }),
    ))));
    let problem = cases_section(&html);

    let panic = problem
        .find("<code>src/discounts.rs:7:5</code>")
        .expect("The helper's panic is shown");
    let caller = problem
        .find("<code>Called from tests/checkout_scenarios.rs:31:2</code>")
        .expect("The step's call is shown");
    assert!(panic < caller);
    assert_eq!(problem.matches("class=\"giallo-caret\"").count(), 2);
    assert!(
        problem.contains("class=\"giallo-caret-gutter\" aria-hidden=\"true\"></span>\t<span class=\"giallo-caret-target\">^</span></span>")
    );
}

#[test]
fn an_unknown_call_site_names_the_file_and_the_step_evidence_that_was_missing() {
    for (reason, sentence) in [
        (
            CallSiteNotFound::StepNotEntered {
                scenario_file: "tests/checkout_scenarios.rs".into(),
                frames: Vec::new(),
            },
            "The step line that called the failing code is not known because no step was entered in tests/checkout_scenarios.rs.",
        ),
        (
            CallSiteNotFound::NoMatchingFrame {
                scenario_file: "tests/checkout_scenarios.rs".into(),
                step_lines: StepLines {
                    first: 28,
                    last: 32,
                },
                frames: Vec::new(),
            },
            "The step line that called the failing code is not known: no stack frame matched tests/checkout_scenarios.rs, lines 28 to 32.",
        ),
    ] {
        let html = render(&report_failing_at(helper_location(StepCallSite::NotFound(
            reason,
        ))));
        let problem = cases_section(&html);
        assert!(problem.contains(&format!("<p class=\"frame-gap\">{sentence}</p>")));
        assert!(!problem.contains("Called from"));
    }
}
