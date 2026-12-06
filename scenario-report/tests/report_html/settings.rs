use super::{fixtures::*, *};
#[test]
fn the_page_title_and_heading_are_the_title_the_settings_give() {
    let html = render(&RunReport {
        settings: ReportSettings {
            title: "Checkout acceptance".to_owned(),
            slow_after: Duration::from_secs(5),
        },
        ..report_where_every_case_passed()
    });

    assert!(html.contains("<title>Checkout acceptance</title>"));
    assert!(html.contains("<h1>Checkout acceptance</h1>"));
    assert!(!html.contains("Scenario report"));
}

#[test]
fn a_case_whose_latest_attempt_took_the_slow_threshold_is_marked_slow() {
    let html = render(&RunReport {
        settings: ReportSettings {
            title: "Scenario report".to_owned(),
            slow_after: Duration::from_millis(16),
        },
        ..report_where_every_case_passed()
    });

    let rows = summary_rows(&html);
    let [standard, empty] = rows.as_slice() else {
        panic!("Two case rows: {rows:?}");
    };
    assert!(standard.contains("<span class=\"duration slow\">Slow · 16 ms</span>"));
    assert!(empty.contains("<span class=\"duration\">2 ms</span>"));
    assert!(!empty.contains("slow"), "A 2 ms case is not slow: {empty}");
}
