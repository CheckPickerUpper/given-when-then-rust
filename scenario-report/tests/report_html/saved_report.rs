use std::io::Write;

use camino::Utf8Path;
use given_when_then_report::ReportReadRefusal;
use tempfile::NamedTempFile;

use super::{fixtures::*, *};

fn open_saved_report(json: &str) -> Result<RunReport, ReportReadRefusal> {
    let mut saved = NamedTempFile::new().expect("A file for the saved report");
    saved
        .write_all(json.as_bytes())
        .expect("The fixture writes");
    let path = Utf8Path::from_path(saved.path()).expect("The report path is UTF-8");
    read_run_report(path)
}

#[test]
fn a_saved_report_with_an_unknown_reason_does_not_decode_into_a_report() {
    let saved = |kind: &str| {
        json!({
            "schema_version": 1,
            "run": serde_json::to_value(run_facts(TestRunner::CargoTest)).expect("Run facts are JSON"),
            "settings": serde_json::to_value(report_settings()).expect("Settings are JSON"),
            "features": [{
                "name": "Checkout",
                "sections": [{ "kind": "scenario", "scenario": {
                    "behavior": "checkout.discount",
                    "sentence": "A member gets a discount",
                    "tags": [],
                    "body": {
                        "kind": "written",
                        "steps": { "given": "A cart", "when": "Checkout", "then": "A discount" },
                        "run": { "kind": "runs" },
                        "cases": { "kind": "single", "case": {
                            "binary": "shop",
                            "native_test": "scenario_checkout_ddiscount",
                            "outcome": {
                                "status": "incomplete", "reason": { "kind": kind }, "attempts": [],
                                "output": { "kind": "checked", "capture": {
                                    "kind": "not_captured", "reason": { "kind": "cargo_test" }
                                }}
                            }
                        }}
                    }
                }}]
            }],
            "unmatched_attempts": [],
            "read_issues": []
        })
        .to_string()
    };

    open_saved_report(&saved("missing_result")).expect("A known reason decodes");
    let refusal = open_saved_report(&saved("result_from_the_future"))
        .expect_err("An unknown reason is refused");
    let ReportReadRefusal::Decode { source, .. } = refusal else {
        panic!("An unknown reason gives a decode refusal: {refusal}");
    };
    assert_eq!(source.classify(), serde_json::error::Category::Data);
    assert!(
        source
            .to_string()
            .contains("unknown variant `result_from_the_future`")
    );
}

#[test]
fn a_saved_case_passes_on_retry_after_an_earlier_panic() {
    let render_saved = |earlier| {
        let saved = saved_report_of_a_retried_case(earlier);
        render(&open_saved_report(&saved).expect("The saved report decodes"))
    };

    let retried = render_saved(panicked_in_then());
    assert!(retried.contains("<details class=\"case\" data-status=\"Passed\" data-tags=\"\""));
    assert!(retried.contains("Failed once · passed on retry"));
    assert!(retried.contains("<span class=\"step-label\">Then</span> The price drops"));
    let passed = render_saved(AttemptOutcome::Passed);
    assert!(passed.contains("<details class=\"case\" data-status=\"Passed\" data-tags=\"\""));
    assert!(!passed.contains("<details class=\"case\" data-status=\"Failed\""));
    assert!(!passed.contains(">Failed<"));
}

#[test]
fn a_saved_report_with_a_tag_not_in_lower_snake_case_does_not_decode() {
    let mut saved: serde_json::Value =
        serde_json::from_str(&saved_report_of_a_retried_case(AttemptOutcome::Passed))
            .expect("The saved report is JSON");
    *saved
        .pointer_mut("/features/0/sections/0/scenario/tags")
        .expect("The saved scenario has tags") = json!(["Payments"]);

    let refusal = open_saved_report(&saved.to_string()).expect_err("A bad tag is refused on read");
    let ReportReadRefusal::Decode { source, .. } = refusal else {
        panic!("A bad tag gives a decode refusal: {refusal}");
    };
    assert!(
        source
            .to_string()
            .contains("The tag \"Payments\" is not lower snake case, such as gift_cards"),
        "{source}"
    );
}
