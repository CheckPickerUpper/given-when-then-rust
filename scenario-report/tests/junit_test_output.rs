//! Reading the test output nextest keeps in its JUnit report.

// Clippy's allow-*-in-tests covers #[cfg(test)] code and does not count a workspace member's tests/ folder (rust-clippy#13981).
#![cfg(test)]

use camino::Utf8PathBuf;
use given_when_then_report::{
    JunitCaseOutput, JunitOutput, JunitTestOutput, OutputGap, OutputStream, RunOutputs,
    read_junit_outputs,
};

/// A fixture's path; the test runners start integration tests in the package directory.
fn fixture(name: &str) -> Utf8PathBuf {
    Utf8PathBuf::from("tests/fixtures").join(name)
}

fn test_named<'outputs>(tests: &'outputs [JunitTestOutput], name: &str) -> &'outputs JunitOutput {
    let found = tests
        .iter()
        .find(|test| test.test == name)
        .unwrap_or_else(|| panic!("The JUnit report lists {name}"));
    assert_eq!(found.binary, "given-when-then::checkout_scenarios");
    junit_latest_output(found)
}

fn junit_latest_output(test: &JunitTestOutput) -> &JunitOutput {
    match &test.capture {
        JunitCaseOutput::Completed(attempts) | JunitCaseOutput::RejectedFlaky { attempts, .. } => {
            &attempts.latest.output
        }
        JunitCaseOutput::Skipped { output } => output,
    }
}

#[test]
fn a_failed_test_keeps_what_it_printed_and_a_passing_test_keeps_nothing() {
    let path = fixture("nextest_failing_run.xml");

    let RunOutputs::Junit {
        path: read_from,
        tests,
    } = read_junit_outputs(&path)
    else {
        panic!("The fixture is a JUnit report nextest wrote");
    };

    assert_eq!(read_from, path);
    assert_eq!(tests.len(), 5);
    let JunitOutput::Captured { stdout, stderr } = test_named(
        &tests,
        "scenario_checkout_dmember_udiscount_example_large_order",
    ) else {
        panic!("nextest keeps a failed test's output");
    };
    assert!(stdout.contains("receipt discount 2500\n"), "{stdout}");
    assert!(stderr.contains("  left: 2500\n right: 2501\n"), "{stderr}");
    assert!(matches!(
        test_named(&tests, "scenario_checkout_dempty_uorder"),
        JunitOutput::NotKept
    ));
}

#[test]
fn an_entry_with_one_stream_keeps_it_and_leaves_the_other_entries_whole() {
    let RunOutputs::Junit { tests, .. } = read_junit_outputs(&fixture("junit_one_stream.xml"))
    else {
        panic!("The fixture is a JUnit report");
    };

    let outputs: Vec<(&str, &str, &JunitOutput)> = tests
        .iter()
        .map(|test| {
            (
                test.binary.as_str(),
                test.test.as_str(),
                junit_latest_output(test),
            )
        })
        .collect();
    let [
        (
            "shop::checkout",
            "scenario_checkout_dreceipt",
            JunitOutput::OneStream {
                kept: OutputStream::Stdout,
                text: receipt,
            },
        ),
        ("shop::checkout", "scenario_checkout_dtotal", JunitOutput::Captured { stdout, stderr }),
    ] = outputs.as_slice()
    else {
        panic!("Both entries come back, the receipt with its one stream: {outputs:?}");
    };
    assert!(receipt.contains("receipt printed"), "{receipt}");
    assert!(stdout.contains("total printed"), "{stdout}");
    assert!(stderr.contains("total panicked"), "{stderr}");
}

#[test]
fn a_run_that_wrote_no_junit_report_names_the_path_it_expected() {
    let expected = fixture("no_such_report.xml");

    let outputs = read_junit_outputs(&expected);

    let RunOutputs::NotCaptured {
        reason: OutputGap::JunitMissing { expected: named },
    } = outputs
    else {
        panic!("A missing report is JunitMissing: {outputs:?}");
    };
    assert_eq!(named, expected);
}

#[test]
fn a_file_that_is_not_a_junit_report_is_unreadable_with_the_parser_message() {
    let path = Utf8PathBuf::from("Cargo.toml");

    let outputs = read_junit_outputs(&path);

    let RunOutputs::NotCaptured {
        reason: OutputGap::JunitUnreadable {
            path: named,
            message,
        },
    } = outputs
    else {
        panic!("A file that is not JUnit XML is unreadable: {outputs:?}");
    };
    assert_eq!(named, path);
    assert_ne!(message, "");
}
