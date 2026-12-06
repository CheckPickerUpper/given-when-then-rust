use camino::Utf8Path;
use given_when_then_report::{HtmlReportPaths, write_html_report};
use tempfile::NamedTempFile;

use super::{fixtures::*, *};

fn report_with_commands(runner: TestRunner, cases: Vec<(&str, &str, ScenarioRun)>) -> RunReport {
    let sections = cases
        .into_iter()
        .enumerate()
        .map(
            |(index, (binary, native_test, run))| FeatureSection::Scenario {
                scenario: ReportScenario {
                    behavior: format!("checkout.rerun_{index}"),
                    sentence: format!("Scenario {index}"),
                    tags: Vec::new(),
                    body: written(
                        steps_of("A cart", "The shopper pays", "The total is correct"),
                        run,
                        ReportCases::Single {
                            case: Box::new(ReportCase {
                                binary: binary.to_owned(),
                                native_test: native_test.to_owned(),
                                outcome: CaseOutcome::NotRun {
                                    exclusion: Exclusion::NameFilter,
                                },
                                native_assertions: Vec::new(),
                            }),
                        },
                    ),
                },
            },
        )
        .collect();
    let mut report = one_checkout_report(sections);
    report.run.runner = runner;
    report
}

#[test]
fn cargo_case_rows_copy_their_saved_case_keys() {
    let report = report_with_commands(
        TestRunner::CargoTest,
        vec![
            ("shop", "unit_case", ScenarioRun::Runs),
            ("shop-derive", "macro_case", ScenarioRun::Runs),
            ("shop::checkout", "integration_case", ScenarioRun::Runs),
            ("shop::bin/register", "binary_case", ScenarioRun::Runs),
            ("shop::example/receipt", "example_case", ScenarioRun::Runs),
            ("shop::bench/checkout", "benchmark_case", ScenarioRun::Runs),
            (
                "shop::checkout",
                "native test; still one argument",
                ScenarioRun::Skipped {
                    reason: "Service unavailable".to_owned(),
                },
            ),
        ],
    );
    let html = render(&report);
    for command in [
        "cargo given-when-then rerun --from report.json --case checkout.rerun_0",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_1",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_2",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_3",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_4",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_5",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_6",
    ] {
        assert!(
            html.contains(&format!("data-command=\"{command}\"")),
            "{command}"
        );
    }
    assert!(html.contains("<code data-lang=\"shellscript\">"));
    assert!(html.contains("aria-label=\"Copy rerun command\">Copy rerun command</button>"));
    assert!(!html.contains(">Copy</button>"));
}

#[test]
fn nextest_case_rows_copy_saved_keys_including_skipped_scenarios() {
    let report = report_with_commands(
        TestRunner::Nextest,
        vec![
            ("shop::checkout", "native_case", ScenarioRun::Runs),
            (
                "shop::checkout",
                "native_skipped",
                ScenarioRun::Skipped {
                    reason: "Service unavailable".to_owned(),
                },
            ),
        ],
    );
    let html = render(&report);
    for command in [
        "cargo given-when-then rerun --from report.json --case checkout.rerun_0",
        "cargo given-when-then rerun --from report.json --case checkout.rerun_1",
    ] {
        assert!(
            html.contains(&format!("data-command=\"{command}\"")),
            "{command}"
        );
    }
}

#[test]
fn unavailable_reruns_keep_their_evidence_and_to_do_details_say_they_have_no_test() {
    let report = report_with_commands(
        TestRunner::CargoTest,
        vec![
            ("shop::custom/checkout", "", ScenarioRun::Runs),
            ("shop", "native_test", ScenarioRun::Runs),
        ],
    );
    let file = NamedTempFile::new().expect("The fixture has an HTML file");
    let html_path = Utf8Path::from_path(file.path()).expect("The fixture path is UTF-8");
    write_html_report(
        &report,
        HtmlReportPaths {
            html: html_path,
            report_json: Utf8Path::new("a\0b"),
        },
    )
    .expect("The report renders with each refusal");
    let html = std::fs::read_to_string(html_path).expect("The page is written");
    assert!(html.contains("shop::custom/checkout"));
    assert!(html.contains("Case &#34;checkout.rerun_0&#34; has no native test"));
    assert!(html.contains("native_test"));
    assert!(html.contains("a\\0b"));
    assert!(html.contains("cannot shell-quote string containing nul byte"));
    assert!(!html.contains("data-command=\""));

    let todo = render(&one_checkout_report(vec![gift_card_to_do()]));
    assert!(todo.contains("<details class=\"case-details\">"));
    assert!(todo.contains("This to-do scenario has no test to rerun."));
    assert!(!todo.contains("data-command=\""));
}
