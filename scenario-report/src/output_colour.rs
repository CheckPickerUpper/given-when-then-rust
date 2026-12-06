//! Safe HTML for printed ANSI colours and plain ERROR and WARN words.

use std::borrow::Cow;

use ansi_to_html::Converter;
use askama::filters::Safe;

pub(super) enum StreamPrints<'text> {
    Nothing,
    Printed { output: PrintedOutputText<'text> },
}

pub(super) struct PrintedOutputText<'text> {
    pub(super) line_count: usize,
    pub(super) colour: OutputColour<'text>,
}

pub(super) enum OutputColour<'text> {
    Coloured {
        html: Safe<String>,
    },
    Uncoloured {
        text: Cow<'text, str>,
        source: ansi_to_html::Error,
    },
}

pub(super) fn colour_stream(text: Cow<'_, str>) -> StreamPrints<'_> {
    if text.is_empty() {
        return StreamPrints::Nothing;
    }
    let marked = mark_log_levels(&text);
    match Converter::new()
        .four_bit_var_prefix(Some("report-ansi-".to_owned()))
        .convert(&marked)
    {
        Ok(html) => {
            let visible = converted_text(&html);
            if visible.trim().is_empty() {
                return StreamPrints::Nothing;
            }
            StreamPrints::Printed {
                output: PrintedOutputText {
                    line_count: html_line_count(&visible),
                    colour: OutputColour::Coloured { html: Safe(html) },
                },
            }
        }
        Err(source) => StreamPrints::Printed {
            output: PrintedOutputText {
                line_count: html_line_count(pre_text_start(&text)),
                colour: OutputColour::Uncoloured { text, source },
            },
        },
    }
}

fn pre_text_start(text: &str) -> &str {
    // A pre element discards its first newline when it immediately follows the opening tag.
    text.strip_prefix("\r\n")
        .or_else(|| text.strip_prefix(['\r', '\n']))
        .unwrap_or(text)
}

fn converted_text(html: &str) -> Cow<'_, str> {
    // The converter escapes input angle brackets, leaving only its inline styling tags here.
    let visible = pre_text_start(html);
    let Some((first, rest)) = visible.split_once('<') else {
        return Cow::Borrowed(visible);
    };
    let mut text = first.to_owned();
    for fragment in rest.split('<') {
        if let Some((_, following_text)) = fragment.split_once('>') {
            text.push_str(following_text);
        }
    }
    Cow::Owned(text)
}

fn html_line_count(text: &str) -> usize {
    if text.contains('\r') {
        return text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .count();
    }
    text.lines().count()
}

fn word_boundary(character: char) -> bool {
    !(character.is_alphanumeric() || character == '_')
}

fn mark_log_levels(text: &str) -> String {
    let mut marked = String::new();
    for line in text.split_inclusive('\n') {
        if line.contains('\x1b') {
            marked.push_str(line);
            continue;
        }
        for piece in line.split_inclusive(word_boundary) {
            let word = piece.trim_end_matches(word_boundary);
            match word {
                "ERROR" => marked.push_str("\x1b[1;31mERROR\x1b[0m"),
                "WARN" => marked.push_str("\x1b[1;33mWARN\x1b[0m"),
                _ => marked.push_str(word),
            }
            marked.push_str(piece.trim_prefix(word));
        }
    }
    marked
}
