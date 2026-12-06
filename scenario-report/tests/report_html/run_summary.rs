use super::{fixtures::*, *};
#[test]
fn the_result_line_gives_each_outcome_count() {
    let html = render(&report_with_a_failed_passed_and_not_run_case());

    assert!(html.contains("<p class=\"result\" data-status=\"Failed\">"));
    assert!(html.contains("1 failed · 2 passed · 1 not run</p>"));
}

#[test]
fn the_count_buttons_list_each_status_in_report_order_and_start_unpressed() {
    let html = render(&report_with_a_failed_passed_and_not_run_case());

    assert_eq!(
        count_button_statuses(&html),
        ["Failed", "Passed", "Not run"]
    );
    assert!(html.contains("1 failed</button>"));
    assert!(html.contains("2 passed</button>"));
    assert!(html.contains("1 not run</button>"));
    assert_eq!(html.matches("aria-pressed=\"false\"").count(), 3);
}

#[test]
fn the_verdict_counts_each_status_in_the_order_failed_passed_not_run() {
    let report = report_with_a_failed_passed_and_not_run_case();

    assert_eq!(
        verdict_text(&report),
        "4 cases: 1 failed, 2 passed, 1 not run"
    );
}

#[test]
fn a_run_where_every_case_passed_has_no_problems_and_no_row_names_its_status_in_words() {
    let html = render(&report_where_every_case_passed());

    assert!(html.contains("<p class=\"result\" data-status=\"Passed\">"));
    assert!(html.contains("2 passed</p>"));
    assert!(!html.contains("<section class=\"problems\">"));
    let rows = summary_rows(&html);
    assert_eq!(rows.len(), 2, "Each case has one row");
    for row in rows {
        assert!(
            row.contains("<span class=\"visually-hidden\">Passed</span>"),
            "The row names its status for screen readers: {row}"
        );
        let visible = without_visually_hidden_labels(row);
        for word in ["Verified", "Passed", "Failed"] {
            assert!(
                !visible.contains(word),
                "The row shows {word:?} as text: {visible}"
            );
        }
    }
}

#[test]
fn a_run_with_no_scenarios_says_so_in_its_result() {
    let html = render(&report_of_a_run_with(&[]));

    assert!(html.contains("<p class=\"result\">No scenarios in this run</p>"));
}

#[test]
fn a_run_where_no_case_ran_counts_the_cases_that_did_not_run() {
    let html = render(&one_checkout_report(vec![empty_order_case(
        CaseOutcome::NotRun {
            exclusion: Exclusion::NameFilter,
        },
    )]));

    assert!(html.contains("<p class=\"result\" data-status=\"Not run\">"));
    assert!(html.contains("1 not run</p>"));
    assert!(!html.contains("<section class=\"problems\">"));
}

#[test]
fn a_run_with_an_incomplete_case_counts_it_in_the_verdict_and_problems() {
    let html = render(&one_checkout_report(vec![
        empty_order_case(CaseOutcome::Incomplete {
            reason: IncompleteReason::MissingResult,
            attempts: Vec::new(),
            output: cargo_incomplete_output(),
        }),
        FeatureSection::Scenario {
            scenario: single_scenario(
                "checkout.coupon",
                "A member redeems a coupon",
                "scenario_checkout_dcoupon",
                ran_once(
                    "coupon.json",
                    ScenarioCase::Single {
                        behavior: "checkout.coupon".to_owned(),
                    },
                    AttemptOutcome::Passed,
                    Duration::from_millis(3),
                    "1970-01-01T00:00:12Z",
                ),
            ),
        },
    ]));

    assert!(html.contains("<p class=\"result\" data-status=\"Incomplete\">"));
    assert!(html.contains("1 incomplete · 1 passed</p>"));
    assert!(html.contains("<p class=\"problem-count\">1 case without a result</p>"));
    assert!(html.contains("No result was saved"));
}

#[test]
fn every_status_has_its_mark_and_colour_in_the_stylesheet() {
    let stylesheet = include_str!("../../src/report_page.css");
    for kind in StatusKind::iter() {
        let label = <&'static str>::from(kind);
        assert!(
            stylesheet.contains(&format!("[data-status=\"{label}\"] .mark::before")),
            "The stylesheet draws the mark of {label:?}"
        );
        assert!(
            stylesheet.contains(&format!("[data-status=\"{label}\"] {{ --status:")),
            "The stylesheet colours {label:?}"
        );
    }
}
