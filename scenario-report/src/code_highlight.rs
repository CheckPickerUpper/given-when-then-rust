//! Source code drawn as highlighted HTML in GitHub's light and dark colours.

use std::num::NonZeroUsize;

use askama::Template;
use askama::filters::Safe;
use camino::Utf8Path;
use giallo::{
    Color, FontStyle, HighlightOptions, HighlightedCode, HtmlRenderer, Registry, RenderOptions,
    Style, ThemeVariant,
};
use thiserror::Error;

/// The colours code is drawn in: the page's light scheme takes the first, its dark scheme the
/// second, through CSS `light-dark()`.
const THEMES: ThemeVariant<&str> = ThemeVariant::Dual {
    light: "github-light",
    dark: "github-dark",
};

/// A language the page shows code in.
#[derive(Clone, Copy, Debug)]
pub(super) enum CodeLanguage {
    Go,
    Rust,
    TypeScript,
    Lua,
    Gleam,
    ShellScript,
    /// A file whose language the page does not know, shown without colours.
    Plain,
}

impl CodeLanguage {
    /// The name of the language's grammar in giallo's built-in registry.
    fn grammar(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::TypeScript => "typescript",
            Self::Lua => "lua",
            Self::Gleam => "gleam",
            Self::ShellScript => "shellscript",
            Self::Plain => giallo::PLAIN_GRAMMAR_NAME,
        }
    }

    /// The language of a source file, read from its extension.
    pub(super) fn of_source(file: &Utf8Path) -> Self {
        match file.extension() {
            Some("rs") => Self::Rust,
            Some("go") => Self::Go,
            Some("ts" | "tsx" | "mts") => Self::TypeScript,
            Some("lua" | "luau") => Self::Lua,
            Some("gleam") => Self::Gleam,
            Some("sh") => Self::ShellScript,
            Some(_) | None => Self::Plain,
        }
    }
}

/// Why code could not be drawn as highlighted HTML.
#[derive(Debug, Error)]
pub enum CodeHighlightRefusal {
    #[error("Cannot load the built-in grammars and themes: {0}")]
    Load(#[source] giallo::Error),
    #[error("Cannot highlight the {grammar} code: {source}")]
    Highlight {
        grammar: &'static str,
        #[source]
        source: giallo::Error,
    },
    #[error("Line {marked_line} is not one of the {line_count} lines shown from line {first_line}")]
    MarkedLineOutside {
        marked_line: u32,
        first_line: NonZeroUsize,
        line_count: usize,
    },
    #[error("Cannot render the highlighted source frame: {source}")]
    RenderFrame {
        #[source]
        source: askama::Error,
    },
}

struct FrameToken<'code> {
    text: &'code str,
    css: String,
}

enum FrameEmphasis {
    Context,
    Marked { caret_prefix: Option<String> },
}

struct FrameLine<'code> {
    number: usize,
    tokens: Vec<FrameToken<'code>>,
    emphasis: FrameEmphasis,
}

#[derive(Template)]
#[template(path = "code_highlight.html")]
struct NumberedFrame<'code> {
    grammar: &'code str,
    css: String,
    lines: Vec<FrameLine<'code>>,
}

fn style_colours(
    styles: ThemeVariant<Style>,
    colour: impl Fn(Style) -> Color,
) -> ThemeVariant<Color> {
    match styles {
        ThemeVariant::Single(style) => ThemeVariant::Single(colour(style)),
        ThemeVariant::Dual { light, dark } => ThemeVariant::Dual {
            light: colour(light),
            dark: colour(dark),
        },
    }
}

fn colour_css(property: &str, colours: ThemeVariant<Color>) -> String {
    match colours {
        ThemeVariant::Single(colour) => format!("{property}:{};", colour.as_hex()),
        ThemeVariant::Dual { light, dark } => {
            format!(
                "{property}:light-dark({},{});",
                light.as_hex(),
                dark.as_hex()
            )
        }
    }
}

fn token_css(styles: ThemeVariant<Style>, defaults: ThemeVariant<Style>) -> String {
    let mut css = colour_css("color", style_colours(styles, |style| style.foreground));
    let backgrounds = style_colours(styles, |style| style.background);
    if backgrounds != style_colours(defaults, |style| style.background) {
        css.push_str(&colour_css("background-color", backgrounds));
    }
    let font = match styles {
        ThemeVariant::Single(style) | ThemeVariant::Dual { light: style, .. } => style.font_style,
    };
    for (flag, property) in [
        (FontStyle::BOLD, "font-weight:bold;"),
        (FontStyle::ITALIC, "font-style:italic;"),
    ] {
        if font.contains(flag) {
            css.push_str(property);
        }
    }
    let decorations: Vec<_> = [
        (FontStyle::UNDERLINE, "underline"),
        (FontStyle::STRIKETHROUGH, "line-through"),
    ]
    .into_iter()
    .filter_map(|(flag, name)| font.contains(flag).then_some(name))
    .collect();
    if !decorations.is_empty() {
        css.push_str("text-decoration-line:");
        css.push_str(&decorations.join(" "));
        css.push(';');
    }
    css
}

/// giallo's built-in grammars and themes, loaded once for a page.
pub(super) struct CodeHighlighter {
    registry: Registry,
}

impl CodeHighlighter {
    /// Loads the built-in grammars and themes and links the grammars that refer to each other.
    pub(super) fn builtin() -> Result<Self, CodeHighlightRefusal> {
        let mut registry = Registry::builtin().map_err(CodeHighlightRefusal::Load)?;
        registry.link_grammars();
        Ok(Self { registry })
    }

    /// `lines` numbered from `first_line`, with the line numbered `marked_line` marked.
    pub(super) fn numbered_lines_html(
        &self,
        language: CodeLanguage,
        lines: &[String],
        first_line: NonZeroUsize,
        marked_line: u32,
        column: Option<u32>,
    ) -> Result<Safe<String>, CodeHighlightRefusal> {
        let marked_row = usize::try_from(marked_line)
            .ok()
            .and_then(|line| line.checked_sub(first_line.get()))
            .map(|offset| offset.saturating_add(1))
            .filter(|&row| row <= lines.len())
            .ok_or(CodeHighlightRefusal::MarkedLineOutside {
                marked_line,
                first_line,
                line_count: lines.len(),
            })?;
        let code = lines.join("\n");
        let highlighted = self.highlight(language, &code)?;
        let defaults = match highlighted.theme {
            ThemeVariant::Single(theme) => ThemeVariant::Single(theme.default_style),
            ThemeVariant::Dual { light, dark } => ThemeVariant::Dual {
                light: light.default_style,
                dark: dark.default_style,
            },
        };
        let frame_lines = highlighted
            .tokens
            .iter()
            .zip(lines)
            .enumerate()
            .map(|(offset, (tokens, source))| {
                let emphasis = match offset.saturating_add(1).cmp(&marked_row) {
                    std::cmp::Ordering::Equal => FrameEmphasis::Marked {
                        caret_prefix: column.map(|column| {
                            source
                                .chars()
                                .zip(0..column.saturating_sub(1))
                                .map(|(character, _)| match character {
                                    '\t' => '\t',
                                    _ => ' ',
                                })
                                .collect()
                        }),
                    },
                    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
                        FrameEmphasis::Context
                    }
                };
                FrameLine {
                    number: first_line.get().saturating_add(offset),
                    tokens: tokens
                        .iter()
                        .map(|token| FrameToken {
                            text: &token.text,
                            css: token_css(token.style, defaults),
                        })
                        .collect(),
                    emphasis,
                }
            })
            .collect();
        let width = first_line
            .get()
            .saturating_add(lines.len().saturating_sub(1))
            .to_string()
            .len()
            .max(3);
        let css = format!(
            "{}{}--frame-line-number-width:{width};",
            colour_css("color", style_colours(defaults, |style| style.foreground)),
            colour_css(
                "background-color",
                style_colours(defaults, |style| style.background)
            )
        );
        NumberedFrame {
            grammar: highlighted.language,
            css,
            lines: frame_lines,
        }
        .render()
        .map(Safe)
        .map_err(|source| CodeHighlightRefusal::RenderFrame { source })
    }

    /// `code` without line numbers or a marked line.
    pub(super) fn code_html(
        &self,
        language: CodeLanguage,
        code: &str,
    ) -> Result<Safe<String>, CodeHighlightRefusal> {
        self.html(language, code, &RenderOptions::default())
    }

    fn html(
        &self,
        language: CodeLanguage,
        code: &str,
        options: &RenderOptions,
    ) -> Result<Safe<String>, CodeHighlightRefusal> {
        let highlighted = self.highlight(language, code)?;
        // The page sets its own colour scheme, which `light-dark()` in giallo's styles follows.
        let renderer = HtmlRenderer {
            add_color_scheme: false,
            ..HtmlRenderer::default()
        };
        // giallo escapes the code's text, so its markup is safe to put in the page as it is.
        Ok(Safe(renderer.render(&highlighted, options)))
    }

    fn highlight(
        &self,
        language: CodeLanguage,
        code: &str,
    ) -> Result<HighlightedCode<'_>, CodeHighlightRefusal> {
        let grammar = language.grammar();
        self.registry
            .highlight(code, &HighlightOptions::new(grammar, THEMES))
            .map_err(|source| CodeHighlightRefusal::Highlight { grammar, source })
    }
}
