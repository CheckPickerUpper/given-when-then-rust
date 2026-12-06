use super::fixtures::*;
use super::*;

#[test]
fn settled_groups_start_closed_and_problem_groups_start_open_with_ordered_counts() {
    let mut report = report_where_every_case_passed();
    report
        .features
        .extend(discount_report_with_every_status().features);
    report.features.push(Feature {
        name: "Stock".to_owned(),
        sections: vec![member_discount_rule(vec![example_row(
            "missing",
            0,
            CaseOutcome::Incomplete {
                reason: IncompleteReason::MissingResult,
                attempts: Vec::new(),
                output: cargo_incomplete_output(),
            },
            steps_of("A cart", "The member checks out", "The discount is saved"),
        )])],
    });
    report.features.push(Feature {
        name: "Unrun".to_owned(),
        sections: vec![skipped_store_credit(Exclusion::Ignored), gift_card_to_do()],
    });
    let html = render(&report);
    let cases = cases_section(&html);

    for summary in [
        "<details class=\"group\">\n      <summary><h3>Checkout<span class=\"group-counts\"> · 2 passed</span></h3></summary>",
        "<details class=\"group\">\n        <summary><h4>Members receive a checkout discount<span class=\"group-counts\"> · 1 passed</span></h4></summary>",
        "<details class=\"group\">\n  <summary><h5 class=\"scenario-heading\">A member gets a discount at checkout<span class=\"group-counts\"> · 1 passed</span></h5></summary>",
        "<details class=\"group\" open>\n      <summary><h3>Checkout &#38; Billing<span class=\"group-counts\"> · 1 failed · 1 incomplete · 1 passed · 1 not run</span></h3></summary>",
        "<details class=\"group\" open>\n  <summary><h4 class=\"scenario-heading\">A member gets a discount<span class=\"group-counts\"> · 1 failed · 1 incomplete · 1 passed · 1 not run</span></h4></summary>",
        "<details class=\"group\" open>\n      <summary><h3>Stock<span class=\"group-counts\"> · 1 incomplete</span></h3></summary>",
        "<details class=\"group\" open>\n        <summary><h4>Members receive a checkout discount<span class=\"group-counts\"> · 1 incomplete</span></h4></summary>",
        "<details class=\"group\" open>\n  <summary><h5 class=\"scenario-heading\">A member gets a discount at checkout<span class=\"group-counts\"> · 1 incomplete</span></h5></summary>",
        "<details class=\"group\">\n      <summary><h3>Unrun<span class=\"group-counts\"> · 1 not run · 1 to do</span></h3></summary>",
    ] {
        assert!(cases.contains(summary), "{summary}");
    }
}
