use given_when_then_report::{
    DiscoveryEvidence, RunIdentity, RunObservation, SourceProvenance, WorktreeStatus,
};

use super::*;
pub(super) fn equality_matcher_id() -> given_when_then::MatcherId {
    serde_json::from_str(r#""to_equal""#).expect("The legacy equality matcher ID decodes")
}

pub(super) fn render(report: &RunReport) -> String {
    render_html_report(report).expect("The HTML report renders")
}

pub(super) fn cargo_incomplete_output() -> IncompleteOutput {
    IncompleteOutput::Checked {
        capture: Box::new(CaseCapture::NotCaptured {
            reason: OutputGap::CargoTest,
        }),
    }
}

pub(super) fn run_facts(runner: TestRunner) -> RunFacts {
    let at = "1970-01-01T00:00:00Z"
        .parse::<Timestamp>()
        .expect("A valid time");
    RunFacts {
        id: "run-19700101T000000Z-test".to_owned(),
        started_at: at,
        finished_at: at,
        runner,
        arguments: Vec::new(),
        identity: RunIdentity::NotRecorded,
        discovery: DiscoveryEvidence::NotRecorded,
        source: SourceProvenance {
            commit: RunObservation::Stable {
                value: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            },
            worktree: RunObservation::Stable {
                value: WorktreeStatus {
                    entries: Vec::new(),
                },
            },
        },
        binaries: Vec::new(),
        exit: RunnerExit::Code { code: 0 },
    }
}

pub(super) fn report_settings() -> ReportSettings {
    ReportSettings {
        title: "Scenario report".to_owned(),
        slow_after: Duration::from_secs(5),
    }
}

pub(super) fn panicked_in_then() -> AttemptOutcome<FramedPosition> {
    panicked_at(StepPhase::Then, checkout_assertion())
}

pub(super) fn panicked_at(
    phase: StepPhase,
    location: PanicLocation<FramedPosition>,
) -> AttemptOutcome<FramedPosition> {
    AttemptOutcome::Panicked(Box::new(Panic {
        step: PanicStep::InStep(RecordedStep::primary(phase)),
        message: PanicMessage::Text {
            text: "expected 1000, got 999".to_owned(),
        },
        location,
    }))
}

/// The line of the checkout scenarios that holds the Then step's assertion, with `frame` read
/// around it.
pub(super) fn checkout_assertion_framed(frame: CodeFrame) -> PanicLocation<FramedPosition> {
    PanicLocation::At {
        position: FramedPosition::Point(FramedPoint {
            position: SourcePosition {
                file: "tests/checkout_scenarios.rs".into(),
                line: 31,
                column: 17,
            },
            read_from: "/work/shop/tests/checkout_scenarios.rs".into(),
            frame,
        }),
        call_site: StepCallSite::InStep,
    }
}

/// The Then step's assertion with lines 28 to 34 of the checkout scenarios around it.
pub(super) fn checkout_assertion() -> PanicLocation<FramedPosition> {
    checkout_assertion_framed(lines_from_28(&[
        "        then!(\"The receipt shows the expected discount\", {",
        "            let discount = checkout_discount(case.subtotal_cents);",
        "            // The discount is rounded down to the cent.",
        "            assert_eq!(discount, case.expected_discount_cents);",
        "        });",
        "    });",
        "}",
    ]))
}

pub(super) fn lines_from_28(lines: &[&str]) -> CodeFrame {
    CodeFrame::Read {
        first_line: NonZeroUsize::new(28).expect("28 is not zero"),
        lines: lines.iter().map(|&line| line.to_owned()).collect(),
    }
}

/// A report whose one case panicked at its Then step at `location`.
pub(super) fn report_failing_at(location: PanicLocation<FramedPosition>) -> RunReport {
    one_checkout_report(vec![failed_case_at(
        "checkout.empty_order",
        panicked_at(StepPhase::Then, location),
        TestOutput::NotKept,
    )])
}

pub(super) fn attempt(
    file: &str,
    case: ScenarioCase<String>,
    outcome: AttemptOutcome<FramedPosition>,
    duration: Duration,
    completed_at: &str,
) -> SavedAttempt {
    SavedAttempt {
        file: file.into(),
        gleam_panics: Vec::new(),
        odin_log: None,
        record: ScenarioRecord {
            case,
            outcome,
            attempt: given_when_then::scenario_run::AttemptNumber::Unnumbered,
            duration,
            completed_at: completed_at.parse::<Timestamp>().expect("A valid time"),
        },
    }
}

pub(super) fn example_case(key: &str) -> ScenarioCase<String> {
    ScenarioCase::Example {
        behavior: "checkout.discount".to_owned(),
        key: key.to_owned(),
    }
}

pub(super) fn example_row(
    key: &str,
    discount: u32,
    outcome: CaseOutcome,
    steps: ScenarioSteps,
) -> ReportExampleCase {
    ReportExampleCase {
        key: key.to_owned(),
        values: json!({ "subtotal_cents": discount * 10, "expected_discount_cents": discount }),
        steps,
        case: ReportCase {
            binary: "shop".to_owned(),
            native_test: format!("scenario_checkout_ddiscount_example_{key}"),
            outcome,
            native_assertions: Vec::new(),
        },
    }
}

fn member_steps() -> ScenarioSteps {
    steps_of(
        "A member adds items to their cart",
        "The member checks out",
        "The receipt shows the expected discount",
    )
}

fn cart_steps() -> ScenarioSteps {
    steps_of(
        "A shopper adds a <gift card>",
        "The shopper checks out",
        "The receipt shows the discount",
    )
}

pub(super) fn steps_of(given: &str, when: &str, then: &str) -> ScenarioSteps {
    ScenarioSteps::primary(given.to_owned(), when.to_owned(), then.to_owned())
}

pub(super) fn captured_attempts(
    latest: SavedAttempt,
    earlier: Vec<SavedAttempt>,
    output: TestOutput,
) -> RecordedAttempts {
    RecordedAttempts::Assigned(AttemptSequence {
        latest: RecordedAttempt {
            saved: latest,
            output,
        },
        earlier: earlier
            .into_iter()
            .map(|saved| RecordedAttempt {
                saved,
                output: TestOutput::NotKept,
            })
            .collect(),
    })
}

/// A case that ran once and saved one attempt.
pub(super) fn ran_once(
    file: &str,
    case: ScenarioCase<String>,
    outcome: AttemptOutcome<FramedPosition>,
    duration: Duration,
    completed_at: &str,
) -> CaseOutcome {
    CaseOutcome::Ran {
        attempts: captured_attempts(
            attempt(file, case, outcome, duration, completed_at),
            Vec::new(),
            TestOutput::NotKept,
        ),
    }
}

/// A single scenario whose one attempt panicked at Then, and the output the run has for it.
pub(super) fn failed_case(behavior: &str, output: TestOutput) -> FeatureSection<ReportScenario> {
    failed_case_at(behavior, panicked_in_then(), output)
}

/// A single scenario whose one attempt ended in `panicked`, and the output the run has for it.
pub(super) fn failed_case_at(
    behavior: &str,
    panicked: AttemptOutcome<FramedPosition>,
    output: TestOutput,
) -> FeatureSection<ReportScenario> {
    let latest = attempt(
        &format!("{behavior}.json"),
        ScenarioCase::Single {
            behavior: behavior.to_owned(),
        },
        panicked,
        Duration::from_millis(3),
        "1970-01-01T00:00:10Z",
    );
    FeatureSection::Scenario {
        scenario: single_scenario(
            behavior,
            &format!("Scenario {behavior}"),
            &format!("scenario_{behavior}"),
            CaseOutcome::Ran {
                attempts: captured_attempts(latest, Vec::new(), output),
            },
        ),
    }
}

/// A scenario with one case and fixed steps.
pub(super) fn single_scenario(
    behavior: &str,
    sentence: &str,
    native_test: &str,
    outcome: CaseOutcome,
) -> ReportScenario {
    ReportScenario {
        behavior: behavior.to_owned(),
        sentence: sentence.to_owned(),
        tags: Vec::new(),
        body: written(
            steps_of(
                "A cart",
                "The member checks out",
                "The receipt shows the total",
            ),
            ScenarioRun::Runs,
            ReportCases::Single {
                case: Box::new(ReportCase {
                    binary: "shop".to_owned(),
                    native_test: native_test.to_owned(),
                    outcome,
                    native_assertions: Vec::new(),
                }),
            },
        ),
    }
}

pub(super) fn written(
    steps: ScenarioSteps,
    run: ScenarioRun,
    cases: ReportCases,
) -> ReportScenarioBody {
    ReportScenarioBody::Written(Box::new(WrittenScenario { steps, run, cases }))
}

/// The Rule that groups the member discount scenario, whose examples are `rows`.
pub(super) fn member_discount_rule(rows: Vec<ReportExampleCase>) -> FeatureSection<ReportScenario> {
    FeatureSection::Rule {
        name: "Members receive a checkout discount".to_owned(),
        scenarios: vec![ReportScenario {
            behavior: "checkout.member_discount".to_owned(),
            sentence: "A member gets a discount at checkout".to_owned(),
            tags: Vec::new(),
            body: written(
                member_steps(),
                ScenarioRun::Runs,
                ReportCases::Examples { rows },
            ),
        }],
    }
}

/// The scenario with no examples that checks an empty order, with the outcome of its case.
pub(super) fn empty_order_case(outcome: CaseOutcome) -> FeatureSection<ReportScenario> {
    FeatureSection::Scenario {
        scenario: single_scenario(
            "checkout.empty_order",
            "An empty order has no discount",
            "scenario_checkout_dempty_uorder",
            outcome,
        ),
    }
}

/// A report whose only Feature is Checkout, with the given sections.
pub(super) fn one_checkout_report(sections: Vec<FeatureSection<ReportScenario>>) -> RunReport {
    RunReport {
        matcher_catalog: given_when_then_report::MatcherCatalog::NotRecorded,
        run: run_facts(TestRunner::CargoTest),
        settings: report_settings(),
        features: vec![Feature {
            name: "Checkout".to_owned(),
            sections,
        }],
        unmatched_attempts: Vec::new(),
        read_issues: Vec::new(),
    }
}

/// A member discount whose examples are one that fails, one that passes and one that did not
/// run, beside an empty order that passes.
pub(super) fn report_with_a_failed_passed_and_not_run_case() -> RunReport {
    let coupon_failure = AttemptOutcome::Panicked(Box::new(Panic {
        step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
        message: PanicMessage::Text {
            text: "expected 1300, got 1200".to_owned(),
        },
        location: checkout_assertion(),
    }));
    one_checkout_report(vec![
        member_discount_rule(vec![
            example_row(
                "standard_order",
                1000,
                ran_once(
                    "standard.json",
                    example_case("standard_order"),
                    AttemptOutcome::Passed,
                    Duration::from_millis(16),
                    "1970-01-01T00:00:11Z",
                ),
                member_steps(),
            ),
            example_row(
                "large_order",
                2500,
                CaseOutcome::NotRun {
                    exclusion: Exclusion::NameFilter,
                },
                member_steps(),
            ),
            example_row(
                "coupon_order",
                1300,
                ran_once(
                    "coupon.json",
                    example_case("coupon_order"),
                    coupon_failure,
                    Duration::from_millis(4),
                    "1970-01-01T00:00:12Z",
                ),
                member_steps(),
            ),
        ]),
        empty_order_case(ran_once(
            "empty-order.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:14Z",
        )),
    ])
}

/// A member discount with one passing example, beside an empty order that passes.
pub(super) fn report_where_every_case_passed() -> RunReport {
    one_checkout_report(vec![
        member_discount_rule(vec![example_row(
            "standard_order",
            1000,
            ran_once(
                "standard.json",
                example_case("standard_order"),
                AttemptOutcome::Passed,
                Duration::from_millis(16),
                "1970-01-01T00:00:11Z",
            ),
            member_steps(),
        )]),
        empty_order_case(ran_once(
            "empty-order.json",
            ScenarioCase::Single {
                behavior: "checkout.empty_order".to_owned(),
            },
            AttemptOutcome::Passed,
            Duration::from_millis(2),
            "1970-01-01T00:00:14Z",
        )),
    ])
}

pub(super) fn report_of_a_run_with(arguments: &[&str]) -> RunReport {
    RunReport {
        matcher_catalog: given_when_then_report::MatcherCatalog::NotRecorded,
        run: RunFacts {
            arguments: arguments
                .iter()
                .map(|&argument| argument.to_owned())
                .collect(),
            ..run_facts(TestRunner::Nextest)
        },
        settings: report_settings(),
        features: Vec::new(),
        unmatched_attempts: Vec::new(),
        read_issues: Vec::new(),
    }
}

/// The status each count button names, in the order the buttons appear.
pub(super) fn count_button_statuses(html: &str) -> Vec<&str> {
    attribute_values(
        html,
        "<button type=\"button\" class=\"count\" data-status=\"",
    )
}

/// The tag option values inside `#tag-filter`, in the order they appear.
pub(super) fn tag_option_values(html: &str) -> Vec<&str> {
    let Some(start) = html.find("<select id=\"tag-filter\"") else {
        return Vec::new();
    };
    let select = &html[start..];
    let Some(end) = select.find("</select>") else {
        return Vec::new();
    };
    attribute_values(&select[..end], "<option value=\"")
}

/// The value of the attribute each occurrence of `opening` ends inside, in page order.
pub(super) fn attribute_values<'html>(html: &'html str, opening: &str) -> Vec<&'html str> {
    html.match_indices(opening)
        .filter_map(|(start, opening)| {
            let rest = &html[start + opening.len()..];
            rest.split_once('"').map(|(value, _)| value)
        })
        .collect()
}

pub(super) fn tags(names: &[&str]) -> Vec<Tag> {
    names
        .iter()
        .map(|name| Tag::try_from((*name).to_owned()).expect("The tag is lower snake case"))
        .collect()
}

/// The text of each case row, from just after its opening tag to its closing tag.
pub(super) fn summary_rows(html: &str) -> Vec<&str> {
    html.split("<summary class=\"row\">")
        .skip(1)
        .filter_map(|rest| rest.split_once("</summary>").map(|(row, _)| row))
        .collect()
}

/// The row with every visually hidden label removed, leaving what a reader sees.
pub(super) fn without_visually_hidden_labels(row: &str) -> String {
    let mut visible = String::new();
    let mut rest = row;
    while let Some((before, hidden)) = rest.split_once("<span class=\"visually-hidden\">") {
        visible.push_str(before);
        rest = hidden.split_once("</span>").map_or("", |(_, after)| after);
    }
    visible.push_str(rest);
    visible
}

/// A saved report whose one case ran twice: first with `earlier`, then passing.
pub(super) fn saved_report_of_a_retried_case(earlier: AttemptOutcome<FramedPosition>) -> String {
    let coupon = || ScenarioCase::Single {
        behavior: "checkout.coupon".to_owned(),
    };
    let attempt_json = |file, outcome, completed_at| {
        serde_json::to_value(RecordedAttempt {
            saved: attempt(
                file,
                coupon(),
                outcome,
                Duration::from_millis(4),
                completed_at,
            ),
            output: TestOutput::NotKept,
        })
        .expect("An attempt is JSON")
    };
    json!({
        "schema_version": 1,
        "run": serde_json::to_value(run_facts(TestRunner::CargoTest)).expect("Run facts are JSON"),
        "settings": serde_json::to_value(report_settings()).expect("Settings are JSON"),
        "features": [{
            "name": "Checkout",
            "sections": [{ "kind": "scenario", "scenario": {
                "behavior": "checkout.coupon",
                "sentence": "A member redeems a coupon",
                "tags": [],
                "body": {
                    "kind": "written",
                    "steps": { "given": "A coupon", "when": "The member pays", "then": "The price drops" },
                    "run": { "kind": "runs" },
                    "cases": { "kind": "single", "case": {
                        "binary": "shop",
                        "native_test": "scenario_checkout_dcoupon",
                        "outcome": { "status": "ran", "attempts": {
                            "kind": "assigned",
                            "latest": attempt_json("coupon-retry.json", AttemptOutcome::Passed, "1970-01-01T00:00:13Z"),
                            "earlier": [attempt_json("coupon-first.json", earlier, "1970-01-01T00:00:12Z")],
                        }}
                    }}
                }
            }}]
        }],
        "unmatched_attempts": [],
        "read_issues": []
    })
    .to_string()
}

/// A discount scenario whose four examples end in each of the four statuses.
pub(super) fn discount_report_with_every_status() -> RunReport {
    RunReport {
        matcher_catalog: given_when_then_report::MatcherCatalog::NotRecorded,
        run: run_facts(TestRunner::CargoTest),
        settings: report_settings(),
        features: vec![
            Feature {
                name: "Checkout & Billing".to_owned(),
                sections: vec![FeatureSection::Scenario {
                    scenario: ReportScenario {
                        behavior: "checkout.discount".to_owned(),
                        sentence: "A member gets a discount".to_owned(),
                        tags: Vec::new(),
                        body: written(
                            cart_steps(),
                            ScenarioRun::Runs,
                            ReportCases::Examples {
                                rows: vec![
                                    example_row(
                                        "large_order",
                                        2500,
                                        CaseOutcome::NotRun {
                                            exclusion: Exclusion::NameFilter,
                                        },
                                        cart_steps(),
                                    ),
                                    example_row(
                                        "small_order",
                                        400,
                                        CaseOutcome::Incomplete {
                                            reason: IncompleteReason::MissingResult,
                                            attempts: Vec::new(),
                                            output: cargo_incomplete_output(),
                                        },
                                        cart_steps(),
                                    ),
                                    example_row(
                                        "standard_order",
                                        1000,
                                        CaseOutcome::Ran {
                                            attempts: captured_attempts(
                                                attempt(
                                                    "standard.json",
                                                    example_case("standard_order"),
                                                    AttemptOutcome::Passed,
                                                    Duration::from_millis(16),
                                                    "1970-01-01T00:00:11Z",
                                                ),
                                                Vec::new(),
                                                TestOutput::NotKept,
                                            ),
                                        },
                                        cart_steps(),
                                    ),
                                    example_row(
                                        "coupon_order",
                                        1300,
                                        CaseOutcome::Ran {
                                            attempts: captured_attempts(
                                                attempt(
                                                    "coupon-retry.json",
                                                    example_case("coupon_order"),
                                                    panicked_in_then(),
                                                    Duration::from_millis(14),
                                                    "1970-01-01T00:00:13Z",
                                                ),
                                                vec![attempt(
                                                    "coupon-first.json",
                                                    example_case("coupon_order"),
                                                    panicked_in_then(),
                                                    Duration::from_millis(4),
                                                    "1970-01-01T00:00:12Z",
                                                )],
                                                TestOutput::Captured {
                                                    stdout: "coupon applied\n".to_owned(),
                                                    stderr: String::new(),
                                                },
                                            ),
                                        },
                                        cart_steps(),
                                    ),
                                ],
                            },
                        ),
                    },
                }],
            },
            Feature {
                name: "Receipts".to_owned(),
                sections: Vec::new(),
            },
        ],
        unmatched_attempts: Vec::new(),
        read_issues: Vec::new(),
    }
}

/// The page after its problems: the Features and their cases.
pub(super) fn cases_section(html: &str) -> &str {
    let start = html
        .find("<section class=\"feature\">")
        .expect("The page lists its cases");
    &html[start..]
}

/// The steps of the first case's stack in `html`, one string per step from its state onwards.
pub(super) fn stack_steps(html: &str) -> [&str; 3] {
    let start = html
        .find("<ol class=\"step-stack\">")
        .expect("The case has a step stack");
    let stack = &html[start..];
    let stack = &stack[..stack.find("</ol>").expect("The stack ends")];
    stack
        .split("<li data-state=")
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .expect("The stack has one item per step")
}

/// The problems section of a page: everything from its opening tag to the first Feature.
pub(super) fn problems_section(html: &str) -> &str {
    let start = html
        .find("<section class=\"problems\">")
        .expect("The page lists its problems");
    let end = html
        .find("<section class=\"feature\">")
        .expect("The page lists its cases");
    &html[start..end]
}

pub(super) fn case_body_for_first_problem(html: &str) -> &str {
    let keys = attribute_values(problems_section(html), "data-case=\"");
    let key = keys.first().expect("The problem refers to its case");
    let (_, contents) = cases_section(html)
        .split_once(&format!(
            "<span class=\"case-anchor\" id=\"{key}\"></span>\n  <div class=\"case-body\">"
        ))
        .expect("The case body follows the anchor the problem refers to");
    let (body, _) = contents
        .split_once("\n  </div>\n</details>")
        .expect("The case body ends within its disclosure");
    body
}

/// The skipped store credit scenario, whose only case the run left out for `exclusion`.
pub(super) fn skipped_store_credit(exclusion: Exclusion) -> FeatureSection<ReportScenario> {
    FeatureSection::Scenario {
        scenario: ReportScenario {
            behavior: "checkout.store_credit".to_owned(),
            sentence: "Store credit pays for part of an order".to_owned(),
            tags: Vec::new(),
            body: written(
                steps_of(
                    "A member with store credit",
                    "The member checks out",
                    "Store credit pays for part of the order",
                ),
                ScenarioRun::Skipped {
                    reason: "Waiting on the store credit API".to_owned(),
                },
                ReportCases::Single {
                    case: Box::new(ReportCase {
                        binary: "shop".to_owned(),
                        native_test: "scenario_checkout_dstore_ucredit".to_owned(),
                        outcome: CaseOutcome::NotRun { exclusion },
                        native_assertions: Vec::new(),
                    }),
                },
            ),
        },
    }
}

pub(super) fn gift_card_to_do() -> FeatureSection<ReportScenario> {
    FeatureSection::Scenario {
        scenario: ReportScenario {
            behavior: "checkout.gift_card".to_owned(),
            sentence: "A gift card pays for an order".to_owned(),
            tags: Vec::new(),
            body: ReportScenarioBody::ToDo,
        },
    }
}
