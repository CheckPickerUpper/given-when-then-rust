use given_when_then::expectation::{
    AssertionIntent, AssertionPolarity, ExpectationFailure, RefusedExpectation,
    UnexpectedPassAssertion,
};
use given_when_then::panic_location::{
    CallSiteNotFound, CapturedFrame, FrameFact, FrameFile, MissingPanicLocation, PanicLocation,
    SourcePosition, StepCallSite,
};
use given_when_then::scenario_catalog::ScenarioSteps;
use given_when_then::scenario_run::{
    AttemptNumber, AttemptOutcome, Panic, PanicMessage, PanicStep,
};

use crate::attempt_records::SavedAttempt;
use crate::matcher_catalog::wire_matcher_id;
use crate::run_input_wire::{
    AssertionFailure, AssertionFailureKind, AttemptFailure, AttemptOutput, AttemptResult,
    CaseAttempt, WireAssertionPolarity, WireCallSite, WirePanicLocation, WireSourcePosition,
};
use crate::step_conversion::{
    convert_recorded_step, convert_then_step_position, duration_milliseconds,
    u32_to_usize_saturating, wire_source_position,
};

pub(crate) fn convert_case_attempt(
    saved: SavedAttempt,
    output: AttemptOutput,
    steps: &ScenarioSteps,
) -> CaseAttempt {
    let number = match saved.record.attempt {
        AttemptNumber::Nextest { number } => Some(number),
        AttemptNumber::Unnumbered | AttemptNumber::InvalidNextest { .. } => None,
    };
    CaseAttempt {
        number,
        duration_ms: duration_milliseconds(saved.record.duration),
        completed_at: Some(saved.record.completed_at),
        output,
        result: convert_attempt_outcome(saved.record.outcome, steps),
    }
}

pub(crate) fn convert_unverified_attempt(
    saved: SavedAttempt,
    steps: &ScenarioSteps,
) -> CaseAttempt {
    let output = AttemptOutput::NotCaptured {
        reason: "Attempt output was not assigned because the case is incomplete.".to_owned(),
    };
    convert_case_attempt(saved, output, steps)
}

fn convert_attempt_outcome(
    outcome: AttemptOutcome<SourcePosition>,
    steps: &ScenarioSteps,
) -> AttemptResult {
    match outcome {
        AttemptOutcome::Passed => AttemptResult::Passed,
        AttemptOutcome::NotYetProven(expected) => AttemptResult::NotYetProven {
            step: convert_then_step_position(expected.step),
            assertion: assertion_from_expectation(
                expected.failure,
                AssertionIntent::ExpectedToFail,
                AssertionFailureKind::Mismatch,
                Some(wire_source_position(expected.location.position)),
                convert_call_site(expected.location.call_site),
            ),
            because: expected.because.map(|reason| reason.as_str().to_owned()),
        },
        AttemptOutcome::UnexpectedPass(passed) => AttemptResult::UnexpectedPass {
            step: convert_then_step_position(passed.step),
            assertion: assertion_from_unexpected_pass(
                passed.assertion,
                Some(wire_source_position(passed.location.position)),
                convert_call_site(passed.location.call_site),
            ),
            because: passed.because.map(|reason| reason.as_str().to_owned()),
        },
        AttemptOutcome::Panicked(panic) => AttemptResult::Failed {
            failure: convert_panic(*panic, steps),
        },
    }
}

fn convert_panic(panic: Panic<SourcePosition>, steps: &ScenarioSteps) -> AttemptFailure {
    let step = match panic.step {
        PanicStep::BeforeGiven => None,
        PanicStep::InStep(recorded) => Some(convert_recorded_step(recorded, steps)),
    };
    match (step, panic.message) {
        (Some(step), PanicMessage::Expectation(failure)) => {
            let (position, call_site) = panic_location_parts(panic.location);
            AttemptFailure::Assertions {
                step,
                declaration: None,
                assertions: vec![assertion_from_expectation(
                    failure,
                    AssertionIntent::Required,
                    AssertionFailureKind::Mismatch,
                    position,
                    call_site,
                )],
            }
        }
        (Some(step), PanicMessage::RefusedExpectation(refusal)) => {
            let (position, call_site) = panic_location_parts(panic.location);
            AttemptFailure::Assertions {
                step,
                declaration: None,
                assertions: vec![assertion_from_refusal(refusal, position, call_site)],
            }
        }
        (None, PanicMessage::Expectation(failure)) => AttemptFailure::Panic {
            step: None,
            message: failure.to_string(),
            location: convert_panic_location(panic.location),
        },
        (None, PanicMessage::RefusedExpectation(refusal)) => AttemptFailure::Panic {
            step: None,
            message: refusal.to_string(),
            location: convert_panic_location(panic.location),
        },
        (step, PanicMessage::Text { text }) => AttemptFailure::Panic {
            step,
            message: text,
            location: convert_panic_location(panic.location),
        },
        (step, PanicMessage::NotText) => AttemptFailure::Panic {
            step,
            message: "The test panicked with a non-string payload.".to_owned(),
            location: convert_panic_location(panic.location),
        },
    }
}

fn assertion_from_expectation(
    failure: ExpectationFailure,
    intent: AssertionIntent,
    kind: AssertionFailureKind,
    position: Option<WireSourcePosition>,
    call_site: WireCallSite,
) -> AssertionFailure {
    AssertionFailure {
        kind,
        matcher_id: wire_matcher_id(&failure.matcher),
        matcher_label: failure.call(intent).to_string(),
        polarity: convert_polarity(&failure.polarity),
        expected: failure.expected,
        received: failure.received,
        position,
        call_site,
    }
}

fn assertion_from_refusal(
    refusal: RefusedExpectation,
    position: Option<WireSourcePosition>,
    call_site: WireCallSite,
) -> AssertionFailure {
    assertion_from_expectation(
        refusal.comparison,
        refusal.intent,
        AssertionFailureKind::Refused {
            reason: refusal.reason,
        },
        position,
        call_site,
    )
}

fn assertion_from_unexpected_pass(
    assertion: UnexpectedPassAssertion,
    position: Option<WireSourcePosition>,
    call_site: WireCallSite,
) -> AssertionFailure {
    AssertionFailure {
        kind: AssertionFailureKind::Mismatch,
        matcher_id: wire_matcher_id(&assertion.matcher),
        matcher_label: assertion.call().to_string(),
        polarity: convert_polarity(&assertion.polarity),
        expected: assertion.expected,
        received: assertion.received,
        position,
        call_site,
    }
}

fn convert_polarity(polarity: &AssertionPolarity) -> WireAssertionPolarity {
    match polarity {
        AssertionPolarity::Affirmed => WireAssertionPolarity::Affirmed,
        AssertionPolarity::Negated => WireAssertionPolarity::Negated,
    }
}

fn panic_location_parts(
    location: PanicLocation<SourcePosition>,
) -> (Option<WireSourcePosition>, WireCallSite) {
    match location {
        PanicLocation::At {
            position,
            call_site,
        } => (
            Some(wire_source_position(position)),
            convert_call_site(call_site),
        ),
        PanicLocation::Missing(reason) => (
            None,
            WireCallSite::NotFound {
                reason: missing_panic_location_text(reason).to_owned(),
                frames: Vec::new(),
            },
        ),
    }
}

fn convert_panic_location(location: PanicLocation<SourcePosition>) -> WirePanicLocation {
    match location {
        PanicLocation::At {
            position,
            call_site,
        } => WirePanicLocation::At {
            position: wire_source_position(position),
            call_site: convert_call_site(call_site),
        },
        PanicLocation::Missing(reason) => WirePanicLocation::Missing {
            reason: missing_panic_location_text(reason).to_owned(),
        },
    }
}

fn convert_call_site(call_site: StepCallSite<SourcePosition>) -> WireCallSite {
    match call_site {
        StepCallSite::InStep => WireCallSite::InStep,
        StepCallSite::Called(position) => WireCallSite::Called {
            position: wire_source_position(position),
        },
        StepCallSite::NotFound(reason) => convert_call_site_not_found(reason),
    }
}

fn convert_call_site_not_found(reason: CallSiteNotFound) -> WireCallSite {
    match reason {
        CallSiteNotFound::StepNotEntered {
            scenario_file,
            frames,
        } => WireCallSite::NotFound {
            reason: format!(
                "The step line that called the failing code is not known because no step was entered in {scenario_file}."
            ),
            frames: extract_frame_positions(&frames),
        },
        CallSiteNotFound::NoMatchingFrame {
            scenario_file,
            step_lines,
            frames,
        } => WireCallSite::NotFound {
            reason: format!(
                "The step line that called the failing code is not known: no stack frame matched {scenario_file}, lines {} to {}.",
                step_lines.first, step_lines.last
            ),
            frames: extract_frame_positions(&frames),
        },
    }
}

fn extract_frame_positions(frames: &[CapturedFrame]) -> Vec<WireSourcePosition> {
    let mut positions = Vec::new();
    for frame in frames {
        for symbol in &frame.symbols {
            let (
                FrameFact::Known {
                    value: FrameFile::Utf8 { path },
                },
                FrameFact::Known { value: line },
            ) = (&symbol.file, &symbol.line)
            else {
                continue;
            };
            let Ok(line) = usize::try_from(*line) else {
                continue;
            };
            let column = match symbol.column {
                FrameFact::Known { value } => Some(u32_to_usize_saturating(value)),
                FrameFact::NotReported => None,
            };
            positions.push(WireSourcePosition {
                file: path.clone(),
                line,
                column,
            });
        }
    }
    positions
}

fn missing_panic_location_text(reason: MissingPanicLocation) -> &'static str {
    match reason {
        MissingPanicLocation::NotSeenByHook => {
            "The panic's place in the source was not recorded: another panic hook replaced the one that records it, or the panic was resumed without running a hook"
        }
        MissingPanicLocation::MissingFromPanicInfo => {
            "The standard library gave no place in the source for this panic"
        }
    }
}

pub(crate) fn format_unmatched_attempts_note(attempts: &[SavedAttempt]) -> String {
    let mut lines = Vec::with_capacity(attempts.len());
    for attempt in attempts {
        lines.push(format!(
            "{}: {} ({})",
            attempt.file, attempt.record.case, attempt.record.outcome
        ));
    }
    lines.join("\n")
}

pub(crate) fn example_values_map(
    values: serde_json::Value,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    match values {
        serde_json::Value::Object(map) => Some(map),
        serde_json::Value::Null => None,
        other @ (serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_)
        | serde_json::Value::Array(_)) => {
            let mut map = serde_json::Map::new();
            map.insert("value".to_owned(), other);
            Some(map)
        }
    }
}
