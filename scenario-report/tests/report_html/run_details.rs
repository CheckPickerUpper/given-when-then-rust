use super::{fixtures::*, *};
#[test]
fn the_run_overview_gives_the_workspace_time_zone_and_short_commit() {
    let mut report = report_with_a_failed_passed_and_not_run_case();
    report.run.identity = given_when_then_report::RunIdentity::Recorded {
        workspace: "shop".to_owned(),
        scope: given_when_then_report::RunScope::Original,
        manifest: given_when_then_report::ManifestReplay::NotRecorded,
    };
    let html = render(&report);

    let toolbar_at = html
        .find("<header class=\"report-header\">")
        .expect("The controls are on the page");
    let (_, after) = html[..toolbar_at]
        .split_once("<p class=\"run-line\">")
        .expect("The run line sits above the controls");
    let (line, _) = after.split_once("</p>").expect("The run line ends");
    assert!(line.contains("<strong>shop</strong>"));
    assert!(line.contains(">Jan 1, 1970, 12:00:00 am UTC</time>"));
    assert!(line.contains("<span>commit 0123456</span>"));
    assert!(!line.contains("0123456789abcdef"));
}

#[test]
fn the_run_details_come_last_and_stay_collapsed() {
    let html = render(&report_with_a_failed_passed_and_not_run_case());

    let last_feature = html
        .rfind("<section class=\"feature\">")
        .expect("The cases are listed");
    let details = html
        .find("<details class=\"run-details\">")
        .expect("The run details are on the page");
    assert!(last_feature < details);
    assert!(html[details..].contains("<summary>Run details</summary>"));
}

#[test]
fn the_command_reads_as_one_line_a_shell_accepts() {
    let html = render(&report_of_a_run_with(&[
        "--test",
        "checkout_scenarios",
        "-E",
        "not test(/large_order/)",
    ]));

    let start = html
        .find("<dd class=\"command\">")
        .expect("The run details show the command");
    let command = &html[start..];
    let command = &command[..command.find("</dd>").expect("The command ends")];
    let text: String = command
        .split('<')
        .filter_map(|piece| piece.split_once('>').map(|(_, text)| text))
        .collect();
    assert_eq!(
        text,
        "cargo nextest run --test checkout_scenarios -E &#39;not test(/large_order/)&#39;"
    );
    assert!(command.contains("<code data-lang=\"shellscript\">"));
    // A shell grammar colours the program apart from its arguments.
    let style_of = |word: &str| {
        let (before, _) = command
            .split_once(&format!(">{word}</span>"))
            .expect("The word is its own token");
        before.rsplit_once("<span").map(|(_, span)| span.to_owned())
    };
    assert_ne!(style_of("cargo"), style_of(" checkout_scenarios"));
}

#[test]
fn an_argument_no_shell_can_hold_refuses_the_page() {
    let refusal = render_html_report(&report_of_a_run_with(&["a\0b"]));

    assert!(matches!(refusal, Err(HtmlReportRefusal::Render(_))));
}

#[test]
fn a_partial_run_shows_the_sources_and_details_of_its_saved_results() {
    let coupon = || ScenarioCase::Single {
        behavior: "checkout.coupon".to_owned(),
    };
    let report = RunReport {
        matcher_catalog: given_when_then_report::MatcherCatalog::NotRecorded,
        run: run_facts(TestRunner::Nextest),
        settings: report_settings(),
        features: vec![Feature {
            name: "Checkout".to_owned(),
            sections: vec![FeatureSection::Scenario {
                scenario: ReportScenario {
                    behavior: "checkout.coupon".to_owned(),
                    sentence: "A member redeems a coupon".to_owned(),
                    tags: Vec::new(),
                    body: written(
                        steps_of("A coupon", "The member pays", "The price drops"),
                        ScenarioRun::Runs,
                        ReportCases::Single {
                            case: Box::new(ReportCase {
                                binary: "shop::example/checkout".to_owned(),
                                native_test: "scenario_checkout_dcoupon".to_owned(),
                                outcome: CaseOutcome::Incomplete {
                                    reason: IncompleteReason::ResultForExcludedTest {
                                        exclusion: Exclusion::FilterExpression,
                                    },
                                    output: IncompleteOutput::Unchecked,
                                    attempts: vec![
                                        attempt(
                                            "coupon-first.json",
                                            coupon(),
                                            panicked_in_then(),
                                            Duration::from_millis(91),
                                            "1970-01-01T00:00:17.123456789Z",
                                        ),
                                        attempt(
                                            "coupon-retry.json",
                                            coupon(),
                                            AttemptOutcome::Passed,
                                            Duration::from_millis(21),
                                            "1970-01-01T00:00:23Z",
                                        ),
                                    ],
                                },
                                native_assertions: Vec::new(),
                            }),
                        },
                    ),
                },
            }],
        }],
        unmatched_attempts: vec![attempt(
            "retired.json",
            ScenarioCase::Example {
                behavior: "checkout.retired".to_owned(),
                key: "old_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_nanos(490),
            "1970-01-01T00:00:21Z",
        )],
        read_issues: vec![AttemptReadIssue::DecodeFile {
            file: "broken.json".into(),
            line: 4,
            column: 2,
            error: "Unexpected <input>".to_owned(),
            elapsed: Duration::from_micros(12),
        }],
    };
    let html = render(&report);

    assert!(html.contains(">shop::example/checkout<"));
    assert!(html.contains(">checkout.coupon<"));
    assert!(html.contains(">scenario_checkout_dcoupon<"));
    assert!(html.contains("<p class=\"path\">Checkout</p>"));
    assert!(html.contains("<span class=\"problem-title\">A member redeems a coupon</span>"));
    assert!(html.contains("Excluded by the nextest filter expression"));
    assert!(html.contains(">Panicked at Then<"));
    assert!(html.contains("expected 1000, got 999"));
    assert!(html.contains(">91 ms<"));
    assert!(html.contains("1970-01-01T00:00:17.123456789Z"));
    assert!(html.contains(">coupon-first.json<"));
    assert!(html.contains(">coupon-retry.json<"));
    assert!(html.contains(">retired.json<"));
    assert!(html.contains(
        "<p class=\"attempt-case\"><code>checkout.retired</code> · example <code>old_order</code></p>"
    ));
    assert!(html.contains(">broken.json<"));
    assert!(html.contains("The result file could not be decoded"));
    assert!(html.contains("line 4, column 2"));
    assert!(html.contains("Unexpected &#60;input&#62;"));
    let (recorded_results, _) = html
        .split_once("<details class=\"run-details\">")
        .expect("Run details follow case evidence");
    assert_eq!(recorded_results.matches(">&#60; 1 ms<").count(), 2);
}

#[test]
fn each_unreadable_result_is_named_by_the_part_that_failed() {
    let report = RunReport {
        matcher_catalog: given_when_then_report::MatcherCatalog::NotRecorded,
        run: run_facts(TestRunner::Nextest),
        settings: report_settings(),
        features: Vec::new(),
        unmatched_attempts: Vec::new(),
        read_issues: vec![
            AttemptReadIssue::Directory {
                directory: "attempts".into(),
                error: "No such file or directory".to_owned(),
                elapsed: Duration::from_micros(3),
            },
            AttemptReadIssue::DirectoryEntry {
                directory: "attempts".into(),
                error: "Input/output error".to_owned(),
                elapsed: Duration::from_micros(3),
            },
            AttemptReadIssue::FileName {
                directory: "attempts".into(),
                name: "notes-\u{fffd}.txt".to_owned(),
                elapsed: Duration::from_micros(3),
            },
            AttemptReadIssue::OpenFile {
                file: "coupon-retry.json".into(),
                error: "Permission denied".to_owned(),
                elapsed: Duration::from_micros(3),
            },
            AttemptReadIssue::DecodeFile {
                file: "broken.json".into(),
                line: 4,
                column: 2,
                error: "Unexpected <input>".to_owned(),
                elapsed: Duration::from_micros(3),
            },
        ],
    };
    let html = render(&report);

    for label in [
        "The results directory could not be opened",
        "An entry in the results directory could not be read",
        "A result file has a name that is not UTF-8",
        "The result file could not be opened",
        "The result file could not be decoded",
    ] {
        assert!(html.contains(label), "The page names the failure {label:?}");
    }
}
