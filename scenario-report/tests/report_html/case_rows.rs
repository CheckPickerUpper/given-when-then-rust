use super::{fixtures::*, *};
#[test]
fn each_case_row_names_its_status_with_examples_available_in_the_case() {
    let html = render(&discount_report_with_every_status());

    for status in ["Not run", "Incomplete", "Passed", "Failed"] {
        assert!(
            html.contains(&format!(
                "<details class=\"case\" data-status=\"{status}\" data-tags=\"\""
            )),
            "{status}"
        );
    }
    assert!(html.contains("<span class=\"visually-hidden\">Not run</span>"));
    assert!(html.contains("Excluded by the test name filter"));
    assert!(html.contains("No result was saved"));
    assert!(html.contains("<span class=\"problem-snippet\">expected 1000, got 999</span>"));
    assert!(html.contains(">16 ms<"));
    assert!(html.contains(">Latest attempt · 14 ms<"));
    assert!(html.contains("Subtotal cents 10000 · Expected discount cents 1000"));
    for row in summary_rows(&html) {
        assert!(!row.contains("Subtotal cents"));
    }
    assert!(
        html.contains("<summary><h3>Receipts<span class=\"group-counts\"></span></h3></summary>")
    );
    assert!(!html.contains("<gift card>"));
}

#[test]
fn each_example_row_carries_the_steps_under_a_plain_scenario_heading() {
    let html = render(&discount_report_with_every_status());
    let cases = cases_section(&html);

    assert!(!html.contains("<details class=\"scenario\">"));
    let group = cases
        .find("<section class=\"scenario-group\">")
        .expect("The examples are grouped");
    let heading = &cases[group..];
    assert!(heading.contains("<h4 class=\"scenario-heading\">"));
    let rows = cases.matches("<li><details class=\"case\"").count();
    assert_eq!(rows, 4);
    let given = "<span class=\"step-label\">Given</span> A shopper adds a &#60;gift card&#62;";
    assert_eq!(cases.matches(given).count(), rows);
}

#[test]
fn examples_show_their_own_filled_steps_in_rows_failure_notes_and_problems() {
    let html = render(&one_checkout_report(vec![member_discount_rule(vec![
        example_row(
            "standard_order",
            1000,
            ran_once(
                "standard.json",
                example_case("standard_order"),
                panicked_in_then(),
                Duration::from_millis(2),
                "1970-01-01T00:00:11Z",
            ),
            steps_of(
                "A cart holds 10000 cents",
                "The member pays 10000 cents",
                "The discount is 1000 cents",
            ),
        ),
        example_row(
            "large_order",
            2500,
            ran_once(
                "large.json",
                example_case("large_order"),
                AttemptOutcome::Passed,
                Duration::from_millis(2),
                "1970-01-01T00:00:11Z",
            ),
            steps_of(
                "A cart holds 25000 cents",
                "The member pays 25000 cents",
                "The discount is 2500 cents",
            ),
        ),
    ])]));

    assert_eq!(
        html.matches("<span class=\"step-label\">Given</span> A cart holds 10000 cents")
            .count(),
        1
    );
    assert_eq!(
        html.matches("<span class=\"step-label\">Given</span> A cart holds 25000 cents")
            .count(),
        1
    );
    assert!(html.contains("<span class=\"step-label\">Then</span> The discount is 1000 cents"));
    assert!(
        case_body_for_first_problem(&html)
            .contains("<span class=\"step-label\">When</span> The member pays 10000 cents")
    );
    assert!(cases_section(&html).contains("A member gets a discount at checkout"));
    assert!(!html.contains(
        "<span class=\"step-label\">Then</span> The receipt shows the expected discount"
    ));
}

#[test]
fn an_opened_case_shows_its_steps_and_keeps_its_ids_and_attempts_in_collapsed_details() {
    let html = render(&discount_report_with_every_status());
    let cases = cases_section(&html);

    let anchors = attribute_values(cases, "<span class=\"case-anchor\" id=\"");
    assert_eq!(anchors.len(), 4);
    for (index, id) in anchors.iter().enumerate() {
        let (_, body) = cases
            .split_once(&format!(
                "<span class=\"case-anchor\" id=\"{id}\"></span>\n  <div class=\"case-body\">"
            ))
            .expect("The case body follows its anchor");
        let (body, _) = body
            .split_once("\n  </div>\n</details>")
            .expect("The case body ends within its disclosure");
        let details = body
            .find("<details class=\"case-details\">\n  <summary>Details</summary>")
            .expect("The case has collapsed details");
        let before = &body[..details];
        assert!(before.trim_start().starts_with("<ol class=\"step-stack\">"));
        assert!(!before.contains("<details class=\"failure-steps\""));
        if index < 3 {
            assert!(
                !before.contains("<dl"),
                "Only the steps show before Details"
            );
        } else {
            assert!(before.contains("<li data-state=\"failed\">"));
            assert!(before.contains("<details class=\"failure-source\">"));
        }
        let inside = &body[details..];
        let inside = &inside[..inside.find("</details>").expect("The details end")];
        for value in ["Behavior ID", "Binary", "Native test"] {
            assert!(inside.contains(&format!("<dt>{value}</dt>")), "{value}");
        }
    }
    assert_eq!(html.matches("<dt>Behavior ID</dt>").count(), 4);
    assert!(html.contains("--code-bg: #eef2f6;"));
    assert!(html.contains("--code-ink: #0550ae;"));
    assert!(html.contains("--code-bg: #262c36;"));
    assert!(html.contains("--code-ink: #79c0ff;"));
    assert!(html.contains("dl.values dd > code,"));
}

#[test]
fn a_skipped_case_left_out_as_ignored_shows_the_reason_its_author_gave() {
    let ignored = render(&one_checkout_report(vec![skipped_store_credit(
        Exclusion::Ignored,
    )]));
    let filtered = render(&one_checkout_report(vec![skipped_store_credit(
        Exclusion::NameFilter,
    )]));

    assert!(
        ignored.contains("<span class=\"problem-snippet\">Waiting on the store credit API</span>")
    );
    assert!(!ignored.contains("Excluded by the run’s ignored-test setting"));
    assert!(
        filtered
            .contains("<span class=\"problem-snippet\">Excluded by the test name filter</span>")
    );
    assert!(!filtered.contains("Waiting on the store credit API"));
}

#[test]
fn a_to_do_scenario_is_a_row_with_its_mark_and_sentence_counted_as_to_do() {
    let report = one_checkout_report(vec![
        empty_order_case(ran_once(
            "empty.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:10Z",
        )),
        skipped_store_credit(Exclusion::Ignored),
        gift_card_to_do(),
    ]);
    let html = render(&report);

    assert_eq!(
        verdict_text(&report),
        "3 cases: 1 passed, 1 not run, 1 to do"
    );
    assert_eq!(count_button_statuses(&html), ["Passed", "Not run", "To do"]);
    assert!(html.contains("<details class=\"case\" data-status=\"To do\" data-tags=\"\" data-search=\"Checkout A gift card pays for an order\""));
    assert!(html.contains("<span class=\"visually-hidden\">To do</span>"));
    assert!(html.contains("<span class=\"row-title\">A gift card pays for an order</span>"));
}

#[test]
fn a_run_of_only_to_do_scenarios_says_they_are_still_to_do() {
    let html = render(&one_checkout_report(vec![gift_card_to_do()]));

    assert!(html.contains("1 to do"));
}
