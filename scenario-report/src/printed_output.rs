//! The test's printed streams, with exact runner and panic-hook repetitions left out of HTML.

use std::borrow::Cow;

use given_when_then::panic_location::{PanicLocation, SourcePosition};
use given_when_then::scenario_run::{
    Panic, PanicMessage, ScenarioCase, UnexpectedPass, UnexpectedPassFailure,
};

use super::code_frame::FramedPosition;
use super::output_colour::{PrintedOutputText, StreamPrints, colour_stream};
use super::run_report::AttemptPrints;
use super::test_output::{OutputGap, OutputStream, TestOutput};

/// The repeated runner diagnostic block to strip from standard error when cleaning captured output.
#[derive(Clone, Copy)]
pub(super) enum OutputDiagnostic<'report> {
    Panic(&'report Panic<FramedPosition>),
    UnexpectedPass {
        case: ScenarioCase<&'report str>,
        unexpected_pass: &'report UnexpectedPass<FramedPosition>,
    },
    NoDiagnostic,
}

pub(super) struct PrintedStream<'text> {
    pub(super) stream: OutputStream,
    pub(super) output: PrintedOutputText<'text>,
}

pub(super) enum PrintedStreams<'text> {
    Nothing,
    Printed {
        first: PrintedStream<'text>,
        rest: Vec<PrintedStream<'text>>,
    },
}

pub(super) enum PrintedOutput<'report> {
    Merged {
        prints: StreamPrints<'report>,
    },
    Captured {
        streams: PrintedStreams<'report>,
    },
    OneStream {
        kept: OutputStream,
        prints: StreamPrints<'report>,
    },
    NotKept,
    NotCaptured {
        reason: &'report OutputGap,
    },
    Unassigned,
}

pub(super) fn printed_output<'report>(
    native_test: &str,
    diagnostic: &OutputDiagnostic<'_>,
    output: &AttemptPrints<'report>,
) -> PrintedOutput<'report> {
    let output = match *output {
        AttemptPrints::Assigned(output) => output,
        AttemptPrints::Unassigned(_) => return PrintedOutput::Unassigned,
    };
    match output {
        TestOutput::Merged { text } => PrintedOutput::Merged {
            prints: colour_stream(Cow::Borrowed(text)),
        },
        TestOutput::Captured { stdout, stderr } => PrintedOutput::Captured {
            streams: printed_streams(
                Cow::Owned(clean_stream(
                    stdout,
                    native_test,
                    *diagnostic,
                    OutputStream::Stdout,
                )),
                Cow::Owned(clean_stream(
                    stderr,
                    native_test,
                    *diagnostic,
                    OutputStream::Stderr,
                )),
            ),
        },
        TestOutput::OneStream { kept, text } => PrintedOutput::OneStream {
            kept: *kept,
            prints: colour_stream(Cow::Owned(clean_stream(
                text,
                native_test,
                *diagnostic,
                *kept,
            ))),
        },
        TestOutput::NotKept => PrintedOutput::NotKept,
        TestOutput::NotCaptured { reason } => PrintedOutput::NotCaptured { reason },
    }
}

pub(super) fn missing_stream_text(kept: OutputStream) -> String {
    let missing = match kept {
        OutputStream::Stdout => OutputStream::Stderr,
        OutputStream::Stderr => OutputStream::Stdout,
    };
    format!("{missing} was unavailable.")
}

/// The line count as it appears on a stream disclosure.
pub(super) fn output_line_count_text(line_count: usize) -> String {
    match line_count {
        1 => "1 line".to_owned(),
        count => format!("{count} lines"),
    }
}

pub(super) fn printed_streams<'text>(
    stdout: Cow<'text, str>,
    stderr: Cow<'text, str>,
) -> PrintedStreams<'text> {
    let mut streams = [
        (OutputStream::Stdout, stdout),
        (OutputStream::Stderr, stderr),
    ]
    .into_iter()
    .filter_map(|(stream, text)| match colour_stream(text) {
        StreamPrints::Printed { output } => Some(PrintedStream { stream, output }),
        StreamPrints::Nothing => None,
    });
    match streams.next() {
        Some(first) => PrintedStreams::Printed {
            first,
            rest: streams.collect(),
        },
        None => PrintedStreams::Nothing,
    }
}

enum HarnessLine<'text> {
    Printed(&'text str),
    Harness,
}

struct HarnessLines {
    test_prefix: String,
    case_name: String,
    stdout_header: String,
    stderr_header: String,
}

fn harness_line<'text>(line: &'text str, harness: &HarnessLines) -> HarnessLine<'text> {
    if line == "failures:"
        || line == harness.case_name
        || line == harness.stdout_header
        || line == harness.stderr_header
        || line.starts_with("test result: ")
    {
        return HarnessLine::Harness;
    }
    if let Some(count) = line.strip_prefix("running ").and_then(|text| {
        text.strip_suffix(" tests")
            .or_else(|| text.strip_suffix(" test"))
    }) && !count.is_empty()
        && count.bytes().all(|byte| byte.is_ascii_digit())
    {
        return HarnessLine::Harness;
    }
    match line.strip_prefix(&harness.test_prefix) {
        Some("ok" | "FAILED" | "ignored") => HarnessLine::Harness,
        Some(text) => HarnessLine::Printed(text),
        None => HarnessLine::Printed(line),
    }
}

enum HookHeader {
    ThisPanic,
    Different,
}

fn read_hook_header(line: &str, position: &SourcePosition) -> HookHeader {
    let Some(description) = line.strip_prefix("thread '") else {
        return HookHeader::Different;
    };
    let suffix = format!(
        " panicked at {}:{}:{}:",
        position.file, position.line, position.column
    );
    let Some(thread) = description.strip_suffix(&suffix) else {
        return HookHeader::Different;
    };
    if thread.ends_with('\'') {
        return HookHeader::ThisPanic;
    }
    let Some((_, pid)) = thread.rsplit_once("' (") else {
        return HookHeader::Different;
    };
    let Some(pid) = pid.strip_suffix(')') else {
        return HookHeader::Different;
    };
    if pid.is_empty() || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
        return HookHeader::Different;
    }
    HookHeader::ThisPanic
}

enum HookBlock<'lines, 'text> {
    Removed { remaining: &'lines [&'text str] },
    Kept,
}

fn strip_message_lines<'lines, 'text>(
    lines: &'lines [&'text str],
    message: &str,
) -> Option<&'lines [&'text str]> {
    let mut after_message = lines.iter();
    for expected in message.split('\n') {
        match after_message.next() {
            Some(actual) if *actual == expected.trim_suffix('\r') => (),
            Some(_) | None => return None,
        }
    }
    Some(after_message.as_slice())
}

fn strip_hook<'lines, 'text>(
    lines: &'lines [&'text str],
    panic: &Panic<FramedPosition>,
) -> HookBlock<'lines, 'text> {
    let Some((header, remaining)) = lines.split_first() else {
        return HookBlock::Kept;
    };
    match &panic.location {
        PanicLocation::At {
            position: framed, ..
        } => {
            let Some(point) = framed.point() else {
                return HookBlock::Kept;
            };
            match read_hook_header(header, &point.position) {
                HookHeader::ThisPanic => (),
                HookHeader::Different => return HookBlock::Kept,
            }
        }
        PanicLocation::Missing(_) => return HookBlock::Kept,
    }
    let message = match &panic.message {
        PanicMessage::Text { text } => Cow::Borrowed(text.as_str()),
        PanicMessage::NotText => Cow::Borrowed("Box<dyn Any>"),
        PanicMessage::Expectation(failure) => Cow::Owned(failure.to_string()),
        PanicMessage::RefusedExpectation(refusal) => Cow::Owned(refusal.to_string()),
    };
    let Some(remaining) = strip_message_lines(remaining, &message) else {
        return HookBlock::Kept;
    };
    match remaining.split_first() {
        Some((line, after))
            if *line
                == "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace" =>
        {
            HookBlock::Removed { remaining: after }
        }
        Some(_) | None => HookBlock::Removed { remaining },
    }
}

enum StderrStripper<'report> {
    KeepAll,
    Panic(&'report Panic<FramedPosition>),
    ExactBlock(String),
}

fn stderr_stripper(stream: OutputStream, diagnostic: OutputDiagnostic<'_>) -> StderrStripper<'_> {
    match stream {
        OutputStream::Stdout => StderrStripper::KeepAll,
        OutputStream::Stderr => match diagnostic {
            OutputDiagnostic::NoDiagnostic => StderrStripper::KeepAll,
            OutputDiagnostic::Panic(panic) => StderrStripper::Panic(panic),
            OutputDiagnostic::UnexpectedPass {
                case,
                unexpected_pass,
            } => {
                let failure = UnexpectedPassFailure {
                    case: ScenarioCase::from(case),
                    unexpected_pass: unexpected_pass.clone(),
                };
                StderrStripper::ExactBlock(failure.to_string())
            }
        },
    }
}

fn strip_stderr_block<'lines, 'text>(
    lines: &'lines [&'text str],
    stripper: &StderrStripper<'_>,
) -> HookBlock<'lines, 'text> {
    match stripper {
        StderrStripper::KeepAll => HookBlock::Kept,
        StderrStripper::Panic(panic) => strip_hook(lines, panic),
        StderrStripper::ExactBlock(block) => match strip_message_lines(lines, block) {
            Some(remaining) => HookBlock::Removed { remaining },
            None => HookBlock::Kept,
        },
    }
}

fn clean_stream(
    text: &str,
    native_test: &str,
    diagnostic: OutputDiagnostic<'_>,
    stream: OutputStream,
) -> String {
    let harness = HarnessLines {
        test_prefix: format!("test {native_test} ... "),
        case_name: format!("    {native_test}"),
        stdout_header: format!("---- {native_test} stdout ----"),
        stderr_header: format!("---- {native_test} stderr ----"),
    };
    let stripper = stderr_stripper(stream, diagnostic);
    let lines: Vec<_> = text.lines().collect();
    let mut remaining = lines.as_slice();
    let mut printed = Vec::new();
    while let Some((line, after)) = remaining.split_first() {
        match strip_stderr_block(remaining, &stripper) {
            HookBlock::Removed {
                remaining: after_block,
            } => {
                remaining = after_block;
                continue;
            }
            HookBlock::Kept => (),
        }
        match harness_line(line, &harness) {
            HarnessLine::Printed(text) => printed.push(text),
            HarnessLine::Harness => (),
        }
        remaining = after;
    }
    let mut printed = printed.as_slice();
    while let Some((line, after)) = printed.split_first() {
        if !line.trim().is_empty() {
            break;
        }
        printed = after;
    }
    while let Some((line, before)) = printed.split_last() {
        if !line.trim().is_empty() {
            break;
        }
        printed = before;
    }
    printed.join("\n")
}
