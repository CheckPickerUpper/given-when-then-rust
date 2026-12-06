//! A panic's diagnostic text or the values retained by a typed expectation.

use std::collections::{BTreeMap, BTreeSet};

use given_when_then::expectation::{ExpectationFailure, RefusedExpectation};
use given_when_then::scenario_run::{PanicMessage, UnexpectedPass};
use similar::{ChangeTag, TextDiff};

use super::code_frame::FramedPosition;
use super::report_text::{MAX_COMPARISON_CHARS, compact_value, truncate_chars};

pub(super) const NON_TEXT_PANIC_TEXT: &str = "The panic carried a value that is not text";
const MAX_PLAIN_CHARS: usize = 100;
const CHANGED_VALUE_CONTEXT: usize = 12;

pub(super) enum PanicDisplay<'report> {
    Plain {
        text: &'report str,
    },
    Assertion {
        header: &'report str,
        changes: Vec<ComparisonChange>,
    },
    Expectation(&'report ExpectationFailure),
    Refused(&'report RefusedExpectation),
}

pub(super) enum ExpectationValues<'report> {
    Separate {
        expected: &'report str,
        received: &'report str,
    },
    /// Two different one-line values compared for equality, with the words that differ marked.
    Words {
        expected: &'report str,
        received: &'report str,
        changes: Vec<ComparisonChange>,
    },
    Lines {
        lines: Vec<ComparisonLine>,
    },
}

pub(super) struct ComparisonChange {
    pub(super) kind: ChangeTag,
    pub(super) text: String,
}

pub(super) struct ComparisonLine {
    pub(super) kind: ChangeTag,
    pub(super) text: String,
    pub(super) ending: Option<LineEnding>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, strum::Display)]
pub(super) enum LineEnding {
    #[strum(serialize = "CRLF")]
    CarriageReturnLineFeed,
    #[strum(serialize = "LF")]
    LineFeed,
    #[strum(serialize = "CR")]
    CarriageReturn,
    #[strum(serialize = "No final newline")]
    Unterminated,
}

struct DiffLine<'text> {
    kind: ChangeTag,
    text: &'text str,
    ending: LineEnding,
}

pub(super) struct ValueExcerpt {
    pub(super) text: String,
    pub(super) ending: Option<LineEnding>,
}

/// The panic facts shown before the case's full diagnostic is opened.
pub(super) enum PanicSummary {
    Expectation {
        expected: ValueExcerpt,
        received: ValueExcerpt,
    },
    ExpectationOnlyExpected {
        expected: ValueExcerpt,
    },
    ExpectationOnlyReceived {
        received: ValueExcerpt,
    },
    Assertion {
        left: String,
        right: String,
    },
    Text {
        text: String,
    },
}

/// The unexpected match shown before the case's full diagnostic is opened.
pub(super) enum UnexpectedPassSummary {
    SingleLine { matched: String },
    Multiline,
}

/// The parsed header, left value and right value of a standard `assert_eq!` / `assert_ne!` panic.
pub(super) struct AssertionParts<'report> {
    pub(super) header: &'report str,
    pub(super) left: &'report str,
    pub(super) right: &'report str,
}

pub(super) fn parse_assertion(text: &str) -> Option<AssertionParts<'_>> {
    let (header, values) = text.split_once("\n  left: ")?;
    match header {
        "assertion `left == right` failed" | "assertion `left != right` failed" => (),
        note if note.starts_with("assertion `left == right` failed: ")
            || note.starts_with("assertion `left != right` failed: ") => {}
        _ => return None,
    }
    let (left, right) = values.rsplit_once("\n right: ")?;
    Some(AssertionParts {
        header,
        left,
        right,
    })
}

pub(super) fn panic_display(message: &PanicMessage) -> PanicDisplay<'_> {
    match message {
        PanicMessage::Expectation(failure) => PanicDisplay::Expectation(failure),
        PanicMessage::RefusedExpectation(refusal) => PanicDisplay::Refused(refusal),
        PanicMessage::Text { text } => assertion_display(text),
        PanicMessage::NotText => PanicDisplay::Plain {
            text: NON_TEXT_PANIC_TEXT,
        },
    }
}

fn assertion_display(text: &str) -> PanicDisplay<'_> {
    let Some(parts) = parse_assertion(text) else {
        return PanicDisplay::Plain { text };
    };
    let diff = TextDiff::from_words(parts.left, parts.right);
    PanicDisplay::Assertion {
        header: parts.header,
        changes: diff
            .iter_all_changes()
            .map(|change| ComparisonChange {
                kind: change.tag(),
                text: change.value().to_owned(),
            })
            .collect(),
    }
}

pub(super) fn expectation_values(failure: &ExpectationFailure) -> ExpectationValues<'_> {
    let (expected, received) = (failure.expected.as_str(), failure.received.as_str());
    if failure.matcher.is_value_equality() {
        if expected.contains(['\r', '\n']) || received.contains(['\r', '\n']) {
            return ExpectationValues::Lines {
                lines: comparison_lines(expected, received),
            };
        }
        if expected != received {
            return ExpectationValues::Words {
                expected,
                received,
                changes: TextDiff::from_words(expected, received)
                    .iter_all_changes()
                    .map(|change| ComparisonChange {
                        kind: change.tag(),
                        text: change.value().to_owned(),
                    })
                    .collect(),
            };
        }
    }
    ExpectationValues::Separate {
        expected: &failure.expected,
        received: &failure.received,
    }
}

fn comparison_lines(expected: &str, received: &str) -> Vec<ComparisonLine> {
    let diff = TextDiff::from_lines(expected, received);
    let changes: Vec<_> = diff
        .iter_all_changes()
        .map(|change| {
            let value = change.value();
            let (text, ending) = [
                ("\r\n", LineEnding::CarriageReturnLineFeed),
                ("\n", LineEnding::LineFeed),
                ("\r", LineEnding::CarriageReturn),
            ]
            .into_iter()
            .find_map(|(suffix, ending)| value.strip_suffix(suffix).map(|text| (text, ending)))
            .unwrap_or((value, LineEnding::Unterminated));
            DiffLine {
                kind: change.tag(),
                text,
                ending,
            }
        })
        .collect();
    // An unchanged line separates edits at distinct positions in the values.
    changes
        .chunk_by(|left, right| (left.kind == ChangeTag::Equal) == (right.kind == ChangeTag::Equal))
        .flat_map(comparison_block)
        .collect()
}

fn comparison_block(lines: &[DiffLine<'_>]) -> Vec<ComparisonLine> {
    let mut endings = BTreeMap::<_, BTreeSet<_>>::new();
    for line in lines {
        match line.kind {
            ChangeTag::Equal => (),
            ChangeTag::Delete | ChangeTag::Insert => {
                endings
                    .entry((line.text, line.kind))
                    .or_default()
                    .insert(line.ending);
            }
        }
    }
    let has_one_unterminated_line = lines
        .iter()
        .filter(|line| line.ending == LineEnding::Unterminated)
        .count()
        == 1;
    lines
        .iter()
        .map(|line| {
            let opposite = match line.kind {
                ChangeTag::Delete => Some(ChangeTag::Insert),
                ChangeTag::Insert => Some(ChangeTag::Delete),
                ChangeTag::Equal => None,
            };
            let ending = opposite.and_then(|opposite| {
                let differs = endings
                    .get(&(line.text, opposite))
                    .is_some_and(|endings| endings.iter().any(|&ending| ending != line.ending));
                let lacks_final_newline =
                    has_one_unterminated_line && line.ending == LineEnding::Unterminated;
                (differs || lacks_final_newline).then_some(line.ending)
            });
            ComparisonLine {
                kind: line.kind,
                text: line.text.to_owned(),
                ending,
            }
        })
        .collect()
}

pub(super) fn panic_summary(message: &PanicMessage) -> Option<PanicSummary> {
    match message {
        PanicMessage::Expectation(failure) => match expectation_values(failure) {
            ExpectationValues::Separate { expected, received }
            | ExpectationValues::Words {
                expected, received, ..
            } => {
                let [expected, received] = comparison_excerpts(expected, received)
                    .map(|text| ValueExcerpt { text, ending: None });
                Some(PanicSummary::Expectation { expected, received })
            }
            ExpectationValues::Lines { lines } => multiline_expectation_summary(&lines),
        },
        PanicMessage::RefusedExpectation(refusal) => Some(PanicSummary::Text {
            text: truncate_chars(&refusal.reason, MAX_PLAIN_CHARS),
        }),
        PanicMessage::Text { text } => match parse_assertion(text) {
            Some(parts) => {
                let [left, right] = comparison_excerpts(parts.left, parts.right);
                Some(PanicSummary::Assertion { left, right })
            }
            None => text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(|line| PanicSummary::Text {
                    text: truncate_chars(line, MAX_PLAIN_CHARS),
                }),
        },
        PanicMessage::NotText => Some(PanicSummary::Text {
            text: NON_TEXT_PANIC_TEXT.to_owned(),
        }),
    }
}

fn comparison_excerpts(left: &str, right: &str) -> [String; 2] {
    if left == right {
        return [left, right].map(|value| compact_value(value, MAX_COMPARISON_CHARS));
    }
    let common_prefix = left
        .chars()
        .zip(right.chars())
        .take_while(|(left, right)| left == right)
        .count();
    if common_prefix < MAX_COMPARISON_CHARS - CHANGED_VALUE_CONTEXT {
        return [left, right].map(|value| truncate_chars(value, MAX_COMPARISON_CHARS));
    }
    let start = common_prefix - CHANGED_VALUE_CONTEXT;
    [left, right].map(|value| {
        let excerpt: String = value
            .chars()
            .skip(start)
            .take(MAX_COMPARISON_CHARS)
            .collect();
        format!("…{}", truncate_chars(&excerpt, MAX_COMPARISON_CHARS - 1))
    })
}

fn multiline_expectation_summary(lines: &[ComparisonLine]) -> Option<PanicSummary> {
    let first_change = || {
        lines
            .iter()
            .skip_while(|line| line.kind == ChangeTag::Equal)
            .take_while(|line| line.kind != ChangeTag::Equal)
    };
    let first_expected = first_change().find(|line| line.kind == ChangeTag::Delete);
    let first_received = first_change().find(|line| line.kind == ChangeTag::Insert);
    match (first_expected, first_received) {
        (Some(expected), Some(received)) => {
            let [expected_text, received_text] =
                comparison_excerpts(&expected.text, &received.text);
            let (expected_ending, received_ending) = if expected.ending == received.ending {
                (None, None)
            } else {
                (expected.ending, received.ending)
            };
            Some(PanicSummary::Expectation {
                expected: ValueExcerpt {
                    text: expected_text,
                    ending: expected_ending,
                },
                received: ValueExcerpt {
                    text: received_text,
                    ending: received_ending,
                },
            })
        }
        (Some(expected), None) => Some(PanicSummary::ExpectationOnlyExpected {
            expected: ValueExcerpt {
                text: compact_value(&expected.text, MAX_COMPARISON_CHARS),
                ending: expected.ending,
            },
        }),
        (None, Some(received)) => Some(PanicSummary::ExpectationOnlyReceived {
            received: ValueExcerpt {
                text: compact_value(&received.text, MAX_COMPARISON_CHARS),
                ending: received.ending,
            },
        }),
        (None, None) => lines
            .iter()
            .map(|line| line.text.trim())
            .find(|line| !line.is_empty())
            .map(|line| PanicSummary::Text {
                text: truncate_chars(line, MAX_PLAIN_CHARS),
            }),
    }
}

pub(super) fn unexpected_pass_summary(
    unexpected_pass: &UnexpectedPass<FramedPosition>,
) -> UnexpectedPassSummary {
    let assertion = &unexpected_pass.assertion;
    if assertion.expected.contains('\n') || assertion.received.contains('\n') {
        return UnexpectedPassSummary::Multiline;
    }
    UnexpectedPassSummary::SingleLine {
        matched: compact_value(&assertion.received, MAX_COMPARISON_CHARS),
    }
}
