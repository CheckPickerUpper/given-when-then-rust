use super::{fixtures::*, *};

fn tagged_checkout_report() -> RunReport {
    let passed = |file, behavior: &str| {
        ran_once(
            file,
            ScenarioCase::Single {
                behavior: behavior.to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:10Z",
        )
    };
    let mut store_credit = single_scenario(
        "checkout.store_credit",
        "Store credit pays for part of an order",
        "scenario_checkout_dstore_ucredit",
        passed("credit.json", "checkout.store_credit"),
    );
    store_credit.tags = tags(&["payments", "slow"]);
    let gift_card = ReportScenario {
        behavior: "checkout.gift_card".to_owned(),
        sentence: "A gift card pays for an order".to_owned(),
        tags: tags(&["slow", "gift_cards"]),
        body: ReportScenarioBody::ToDo,
    };
    let example_steps = || {
        steps_of(
            "A member adds items to their cart",
            "The member checks out",
            "The receipt shows the discount",
        )
    };
    let tiered_discount = ReportScenario {
        behavior: "checkout.discount".to_owned(),
        sentence: "Tiered discounts apply to each example order".to_owned(),
        tags: tags(&["payments", "discounts"]),
        body: written(
            example_steps(),
            ScenarioRun::Runs,
            ReportCases::Examples {
                rows: vec![
                    example_row(
                        "small_order",
                        100,
                        ran_once(
                            "small.json",
                            example_case("small_order"),
                            AttemptOutcome::Passed,
                            Duration::from_millis(2),
                            "1970-01-01T00:00:11Z",
                        ),
                        example_steps(),
                    ),
                    example_row(
                        "large_order",
                        500,
                        ran_once(
                            "large.json",
                            example_case("large_order"),
                            AttemptOutcome::Passed,
                            Duration::from_millis(2),
                            "1970-01-01T00:00:12Z",
                        ),
                        example_steps(),
                    ),
                ],
            },
        ),
    };
    one_checkout_report(vec![
        FeatureSection::Scenario {
            scenario: store_credit,
        },
        FeatureSection::Scenario {
            scenario: gift_card,
        },
        FeatureSection::Scenario {
            scenario: tiered_discount,
        },
        empty_order_case(passed("empty.json", "checkout.empty_order")),
    ])
}

#[test]
fn each_case_carries_its_tags_and_the_header_has_a_tag_select_with_case_counts_in_first_seen_order()
{
    let report = tagged_checkout_report();
    let expected_tags = tags(&["payments", "slow", "gift_cards", "discounts"]);
    assert_eq!(
        report.tag_counts(),
        vec![
            TagCount {
                tag: &expected_tags[0],
                count: 3,
            },
            TagCount {
                tag: &expected_tags[1],
                count: 2,
            },
            TagCount {
                tag: &expected_tags[2],
                count: 1,
            },
            TagCount {
                tag: &expected_tags[3],
                count: 2,
            },
        ]
    );
    assert_eq!(
        report.tags(),
        vec![
            &expected_tags[0],
            &expected_tags[1],
            &expected_tags[2],
            &expected_tags[3],
        ]
    );

    let html = render(&report);

    assert_eq!(
        tag_option_values(&html),
        ["", "payments", "slow", "gift_cards", "discounts"]
    );
    assert!(html.contains("<div class=\"tag-select-field\">"));
    assert!(html.contains("<label class=\"filter-label\" for=\"tag-filter\">Tag</label>"));
    assert!(html.contains("<select id=\"tag-filter\" class=\"tag-select\">"));
    assert!(html.contains("<option value=\"\">All tags</option>"));
    assert!(html.contains("<option value=\"payments\">payments (3)</option>"));
    assert!(html.contains("<option value=\"slow\">slow (2)</option>"));
    assert!(html.contains("<option value=\"gift_cards\">gift_cards (1)</option>"));
    assert!(html.contains("<option value=\"discounts\">discounts (2)</option>"));
    assert!(
        html.contains(
            "<button type=\"button\" class=\"clear-filters\" hidden>Clear filters</button>"
        )
    );
    assert!(!html.contains("class=\"tag-filter\""));
    assert!(!html.contains("class=\"tag-filters\""));
    assert!(
        html.contains("<details class=\"case\" data-status=\"Passed\" data-tags=\"payments slow\"")
    );
    assert!(
        html.contains(
            "<details class=\"case\" data-status=\"To do\" data-tags=\"slow gift_cards\""
        )
    );
    assert!(html.contains("<details class=\"case\" data-status=\"Passed\" data-tags=\"\""));
    assert!(html.contains(
        "Store credit pays for part of an order<span class=\"tag\">payments</span><span class=\"tag\">slow</span></span>"
    ));
}

#[test]
fn an_untagged_report_omits_the_tag_select_and_hides_empty_filter_controls() {
    let untagged_html = render(&report_where_every_case_passed());

    assert!(!untagged_html.contains("id=\"tag-filter\""));
    assert!(!untagged_html.contains("class=\"tag-filter\""));
    assert!(untagged_html.contains("<div class=\"filter-controls\" hidden>"));
    assert!(
        untagged_html.contains(
            "<button type=\"button\" class=\"clear-filters\" hidden>Clear filters</button>"
        )
    );
}

#[test]
fn the_page_has_a_hidden_note_for_filters_that_match_no_case() {
    let html = render(&report_where_every_case_passed());

    assert_eq!(html.matches("<div class=\"no-match\" hidden>").count(), 1);
    assert!(html.contains("class=\"clear-search\" hidden>Clear search</button>"));
    assert!(html.contains("class=\"clear-status-filter\" hidden>Clear status filter</button>"));
}

#[test]
fn status_and_tag_filters_sit_inside_a_collapsed_report_filters_panel_controlled_by_filters_button()
{
    let html = render(&report_with_a_failed_passed_and_not_run_case());

    let header_start = html
        .find("<header class=\"report-header\">")
        .expect("The report header is present");
    let header_end = html[header_start..]
        .find("</header>")
        .expect("The report header ends")
        + header_start;
    let header = &html[header_start..header_end];

    let toggle = header
        .find("<button type=\"button\" class=\"filters-toggle\" aria-expanded=\"false\" aria-controls=\"report-filters\">Filters</button>")
        .expect("The Filters toggle button starts collapsed");
    let search = header
        .find("<input id=\"case-search\" type=\"search\"")
        .expect("The search input is inside the sticky header");
    let panel = header
        .find("<div id=\"report-filters\" class=\"filter-bar\" hidden>")
        .expect("The filter chips sit in a hidden panel by default");
    let counts = header
        .find("<div class=\"counts\" role=\"group\" aria-label=\"Filter by status\">")
        .expect("The status counts sit inside the filter panel");
    let controls = header
        .find("<div class=\"filter-controls\"")
        .expect("The filter controls sit below status counts");
    let clear = header
        .find("<button type=\"button\" class=\"clear-filters\" hidden>Clear filters</button>")
        .expect("The Clear filters button starts hidden inside filter controls");
    assert!(
        search < toggle
            && toggle < panel
            && panel < counts
            && counts < controls
            && controls < clear
    );
}

#[test]
fn an_empty_report_omits_the_filters_toggle_and_panel() {
    let html = render(&report_of_a_run_with(&[]));

    assert!(!html.contains("class=\"filters-toggle\""));
    assert!(!html.contains("id=\"report-filters\""));
}

#[test]
fn filter_bar_stylesheet_wraps_status_chips_and_removes_dead_tag_pill_selectors() {
    let stylesheet = include_str!("../../src/report_page.css");

    let counts_start = stylesheet
        .find(".counts {")
        .expect("The stylesheet defines .counts");
    let counts_end = stylesheet[counts_start..]
        .find('}')
        .expect("The .counts rule closes")
        + counts_start;
    let counts_rule = &stylesheet[counts_start..=counts_end];
    assert!(
        counts_rule.contains("flex-wrap: wrap;"),
        "Status chips wrap across rows: {counts_rule}"
    );
    assert!(
        !counts_rule.contains("overflow-x"),
        "Status chips never horizontally scroll: {counts_rule}"
    );
    assert!(
        !stylesheet.contains(".tag-filter"),
        "Dead .tag-filter and .tag-filters selectors are removed"
    );
    assert!(stylesheet.contains(".tag-select {"));
    assert!(stylesheet.contains(".clear-filters"));
}
