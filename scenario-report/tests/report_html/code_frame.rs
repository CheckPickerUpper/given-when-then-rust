use super::{fixtures::*, *};
#[test]
fn a_failed_case_shows_the_highlighted_lines_around_its_panic_with_the_panic_line_marked() {
    let html = render(&report_failing_at(checkout_assertion()));

    let problems = cases_section(&html);
    assert!(
        problems
            .contains("<p class=\"frame-file\"><code>tests/checkout_scenarios.rs:31:17</code></p>")
    );
    let frame_at = problems
        .find("<pre class=\"giallo\"")
        .expect("The lines are highlighted");
    let frame = &problems[frame_at..];
    let numbers: Vec<&str> = frame
        .split("class=\"giallo-ln\"")
        .skip(1)
        .filter_map(|number| {
            let (_, text) = number.split_once('>')?;
            text.split_once('<').map(|(text, _)| text.trim())
        })
        .collect();
    assert_eq!(numbers, ["28", "29", "30", "31", "32", "33", "34"]);
    // Only the marked line has an inline style; the stylesheet draws its marker.
    let [marked] = frame
        .split("<span class=\"giallo-l\"")
        .filter(|line| line.starts_with(" style="))
        .collect::<Vec<_>>()
        .try_into()
        .expect("One line is marked");
    assert!(marked.contains(">31</span>"));
    assert!(marked.contains("expected_discount_cents"));
}

#[test]
fn markup_in_a_framed_line_is_shown_as_text() {
    let html = render(&report_failing_at(checkout_assertion_framed(
        lines_from_28(&[
            "",
            "",
            "",
            "            // <script>alert(1)</script> & more",
        ]),
    )));

    assert!(!html.contains("<script>alert"));
    assert!(html.contains("&#60;script&#62;alert(1)&#60;/script&#62; &#38; more"));
}

#[test]
fn the_panic_column_has_a_caret_below_it_with_tabs_and_character_width_preserved() {
    let html = render(&report_failing_at(checkout_assertion_framed(
        lines_from_28(&["", "", "", "\tlet 🦀 = \"é\"; explode();", "}"]),
    )));
    let frame = cases_section(&html);
    let (panic_line, after) = frame
        .split_once("<span class=\"giallo-caret\" aria-hidden=\"true\">")
        .expect("The panic column is marked on its own line");
    assert!(panic_line.ends_with("</span>\n"));
    assert!(panic_line.contains(">31</span>"));
    let after_gutter = after
        .strip_prefix("<span class=\"giallo-caret-gutter\" aria-hidden=\"true\"></span>")
        .expect("The caret keeps the source line's gutter geometry without a number");
    assert!(
        after_gutter
            .starts_with("\t               <span class=\"giallo-caret-target\">^</span></span>\n")
    );
    assert!(
        !after
            .split_once('\n')
            .expect("The caret line ends")
            .0
            .contains("giallo-ln")
    );
}

#[test]
fn a_panic_without_lines_says_why_in_one_sentence() {
    let sentence = |location| {
        let html = render(&report_failing_at(location));
        let problems = case_body_for_first_problem(&html);
        assert!(!problems.contains("<pre class=\"giallo\""));
        let start = problems
            .find("<p class=\"frame-gap\">")
            .expect("The missing lines are explained");
        let rest = &problems[start + "<p class=\"frame-gap\">".len()..];
        rest[..rest.find("</p>").expect("The sentence ends")].to_owned()
    };

    assert_eq!(
        sentence(checkout_assertion_framed(CodeFrame::Unreadable {
            error: "No such file or directory (os error 2)".to_owned(),
        })),
        "The lines around the panic are missing because /work/shop/tests/checkout_scenarios.rs could not be read: No such file or directory (os error 2)"
    );
    assert_eq!(
        sentence(checkout_assertion_framed(CodeFrame::LineOutsideFile {
            line_count: 12
        })),
        "The panic was on line 31 of /work/shop/tests/checkout_scenarios.rs, which has 12 lines"
    );
    assert_eq!(
        sentence(PanicLocation::Missing(
            MissingPanicLocation::MissingFromPanicInfo
        )),
        "The standard library gave no place in the source for this panic"
    );
    assert_eq!(
        sentence(PanicLocation::Missing(MissingPanicLocation::NotSeenByHook)),
        "The panic&#39;s place in the source was not recorded: another panic hook replaced the one that records it, or the panic was resumed without running a hook"
    );
}

#[test]
fn a_frame_whose_lines_do_not_hold_the_panic_line_refuses_the_page() {
    let report = report_failing_at(checkout_assertion_framed(CodeFrame::Read {
        first_line: NonZeroUsize::new(40).expect("40 is not zero"),
        lines: vec!["}".to_owned()],
    }));

    let refusal = render_html_report(&report).expect_err("The page is refused");

    assert!(matches!(
        refusal,
        HtmlReportRefusal::Highlight(CodeHighlightRefusal::MarkedLineOutside {
            marked_line: 31,
            line_count: 1,
            ..
        })
    ));
}
