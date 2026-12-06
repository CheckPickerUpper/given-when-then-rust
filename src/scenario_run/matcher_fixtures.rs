use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use tempfile::TempDir;

use super::{
    AttemptNumber, RecordedStep, ScenarioCase, ScenarioRecordRefusal, ScenarioRecording,
    ScenarioSource, StepLines, StepPhase, StepTracker, UnexpectedPassFailure, run_scenario_in,
};
use crate::expect;

fn matcher_attempt_directory() -> TempDir {
    let scratch = std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    tempfile::Builder::new()
        .prefix("matcher-fixtures-")
        .tempdir_in(scratch)
        .expect("A matcher attempt directory can be created")
}

fn run_matcher_fixture(
    attempts: &TempDir,
    case: ScenarioCase,
    body: impl FnOnce(&StepTracker),
) -> Result<(), ScenarioRecordRefusal> {
    let recording = ScenarioRecording::new(
        case,
        Some(attempts.path().to_owned()),
        AttemptNumber::Unnumbered,
    );
    run_scenario_in(recording, ScenarioSource { file: file!() }, body)
}

#[test]
fn subsequent_statements_in_then_still_run_after_a_failing_mismatch() {
    let attempts = matcher_attempt_directory();
    let mut reached_after_failing = false;
    run_matcher_fixture(
        &attempts,
        ScenarioCase::Single {
            behavior: "failing.subsequent_runs",
        },
        |steps| {
            const FIRST: u32 = line!() - 1;
            const LAST: u32 = FIRST + 12;
            let then = steps.enter_then(StepLines {
                first: FIRST,
                last: LAST,
            });
            then.check().expect(500_u32).failing().to_equal(1_000_u32);
            reached_after_failing = true;
            expect(2_u32 + 2_u32).to_equal(4_u32);
        },
    )
    .expect("The scenario succeeds with NotYetProven");
    assert!(
        reached_after_failing,
        "Statements after a mismatching `.failing()` must still run"
    );
}

#[test]
fn an_unexpected_pass_unwinds_the_example_identity_and_assertion_location() {
    let attempts = matcher_attempt_directory();
    let mut assertion_line = 0;
    let unwound = std::panic::catch_unwind(AssertUnwindSafe(|| {
        run_matcher_fixture(
            &attempts,
            ScenarioCase::Example {
                behavior: "checkout.discount",
                key: "vip",
            },
            |steps| {
                const FIRST: u32 = line!() - 1;
                const LAST: u32 = FIRST + 12;
                let then = steps.enter_then(StepLines {
                    first: FIRST,
                    last: LAST,
                });
                assertion_line = line!() + 1;
                then.check().expect(1_000_u32).failing().to_equal(1_000_u32);
            },
        )
    }));
    let payload = unwound.expect_err("Unexpected pass must unwind");
    let failure = payload
        .downcast_ref::<UnexpectedPassFailure>()
        .expect("Unwind payload must be UnexpectedPassFailure");
    assert_eq!(
        failure.case,
        ScenarioCase::Example {
            behavior: "checkout.discount".to_owned(),
            key: "vip".to_owned(),
        }
    );
    assert_eq!(
        failure.unexpected_pass.location.position.line,
        assertion_line
    );
    let rendered = failure.to_string();
    assert!(rendered.contains("checkout.discount"));
    assert!(rendered.contains("vip"));
    assert!(rendered.contains(&format!("{}:{assertion_line}:", file!())));
    assert!(rendered.contains("Remove `.failing()`"));
}

#[test]
fn active_scenario_scope_never_leaks_across_runs_on_the_same_thread() {
    let attempts = matcher_attempt_directory();
    run_matcher_fixture(
        &attempts,
        ScenarioCase::Single {
            behavior: "scope.first_mismatch",
        },
        |steps| {
            const FIRST: u32 = line!() - 1;
            const LAST: u32 = FIRST + 10;
            let then = steps.enter_then(StepLines {
                first: FIRST,
                last: LAST,
            });
            then.check().expect(1_u32).failing().to_equal(2_u32);
        },
    )
    .expect("First scenario passes as NotYetProven");

    let unexpected = std::panic::catch_unwind(|| {
        run_matcher_fixture(
            &attempts,
            ScenarioCase::Single {
                behavior: "scope.second_unexpected_pass",
            },
            |steps| {
                const FIRST: u32 = line!() - 1;
                const LAST: u32 = FIRST + 10;
                let then = steps.enter_then(StepLines {
                    first: FIRST,
                    last: LAST,
                });
                then.check().expect(1_u32).failing().to_equal(1_u32);
            },
        )
    });
    assert!(unexpected.is_err());

    let panicked = std::panic::catch_unwind(|| {
        run_matcher_fixture(
            &attempts,
            ScenarioCase::Single {
                behavior: "scope.third_panic",
            },
            |steps| {
                const FIRST: u32 = line!() - 1;
                const LAST: u32 = FIRST + 10;
                steps.enter(
                    RecordedStep::primary(StepPhase::Given),
                    StepLines {
                        first: FIRST,
                        last: LAST,
                    },
                );
                panic!("boom");
            },
        )
    });
    assert!(panicked.is_err());

    run_matcher_fixture(
        &attempts,
        ScenarioCase::Single {
            behavior: "scope.fourth_clean_pass",
        },
        |steps| {
            const FIRST: u32 = line!() - 1;
            const LAST: u32 = FIRST + 10;
            steps.enter(
                RecordedStep::primary(StepPhase::Then),
                StepLines {
                    first: FIRST,
                    last: LAST,
                },
            );
            expect(42_u32).to_equal(42_u32);
        },
    )
    .expect("Clean scenario after previous failing/panicking scenarios must pass");
}
