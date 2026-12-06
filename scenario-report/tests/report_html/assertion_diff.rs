use super::{fixtures::*, *};

fn render_messages(messages: &[&str]) -> String {
    let sections = messages
        .iter()
        .enumerate()
        .map(|(index, text)| {
            failed_case_at(
                &format!("checkout.assertion_{index}"),
                AttemptOutcome::Panicked(Box::new(Panic {
                    step: PanicStep::InStep(RecordedStep::primary(StepPhase::Then)),
                    message: PanicMessage::Text {
                        text: (*text).to_owned(),
                    },
                    location: checkout_assertion(),
                })),
                TestOutput::NotKept,
            )
        })
        .collect();
    render(&one_checkout_report(sections))
}

#[test]
fn equality_and_inequality_assertions_show_neutral_word_diffs_and_keep_embedded_separators() {
    let html = render_messages(&[
        "assertion `left == right` failed: receipt <total>\nfor a member\n  left: red apple < &\n right: green apple < &",
        "assertion `left != right` failed\n  left: same\n right: inner\n right: same",
    ]);
    let problem = cases_section(&html);

    assert!(problem.contains("<pre class=\"assertion-header\">assertion `left == right` failed: receipt &#60;total&#62;\nfor a member</pre>"));
    assert!(problem.contains("<dt>left</dt><dd><pre><mark>red</mark> apple &#60; &#38;</pre>"));
    assert!(problem.contains("<dt>right</dt><dd><pre><mark>green</mark> apple &#60; &#38;</pre>"));
    let (_, inequality) = problem
        .split_once("assertion `left != right` failed")
        .expect("The inequality header is shown");
    let (left, right) = inequality
        .split_once("<dt>right</dt>")
        .expect("The assertion has a right row");
    assert!(
        left.contains("inner"),
        "The last separator ends the left value"
    );
    assert!(right.starts_with("<dd><pre>same</pre>"));
    assert!(!problem.contains("class=\"expected\""));
    assert!(!problem.contains("class=\"received\""));
}

#[test]
fn near_assertion_messages_remain_complete_plain_text() {
    let html = render_messages(&[
        "assertion `left == right` failed unexpectedly\n  left: old\n right: new",
        "assertion `left == right` failed\n  left: old",
        "assertion `left != right` failed\n left: old\n right: new",
    ]);
    let problem = cases_section(&html);

    assert!(problem.contains("<pre class=\"panic-message\">assertion `left == right` failed unexpectedly\n  left: old\n right: new</pre>"));
    assert!(problem.contains(
        "<pre class=\"panic-message\">assertion `left == right` failed\n  left: old</pre>"
    ));
    assert!(problem.contains("<pre class=\"panic-message\">assertion `left != right` failed\n left: old\n right: new</pre>"));
    assert!(!problem.contains("<mark>"));
}
