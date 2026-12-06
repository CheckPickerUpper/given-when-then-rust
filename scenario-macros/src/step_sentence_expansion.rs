//! Expands step sentences into Rust field accesses and formatted text.

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use syn::LitStr;

pub(crate) struct StepSentence {
    pub(crate) literal: LitStr,
    pub(crate) fields: Vec<Ident>,
    format: LitStr,
}

enum SentenceField<'sentence> {
    Example {
        field: Ident,
        remaining: &'sentence str,
    },
    Literal,
}

pub(crate) fn parse_step_sentence(literal: LitStr) -> StepSentence {
    let text = literal.value();
    let mut remaining = text.as_str();
    let mut format = String::new();
    let mut fields = Vec::new();
    while let Some((before, after_open)) = remaining.split_once('<') {
        push_literal(&mut format, before);
        match parse_sentence_field(after_open, literal.span()) {
            SentenceField::Example {
                field,
                remaining: after_close,
            } => {
                format.push_str("{}");
                fields.push(field);
                remaining = after_close;
            }
            SentenceField::Literal => {
                format.push('<');
                remaining = after_open;
            }
        }
    }
    push_literal(&mut format, remaining);
    StepSentence {
        format: LitStr::new(&format, literal.span()),
        literal,
        fields,
    }
}

pub(crate) fn expand_step_sentence(sentence: &StepSentence, example: &Ident) -> TokenStream {
    let format = &sentence.format;
    let fields = &sentence.fields;
    quote!(::std::format!(#format, #(#example.#fields),*))
}

fn parse_sentence_field(after_open: &str, span: Span) -> SentenceField<'_> {
    let Some((name, remaining)) = after_open.split_once(|character: char| {
        !(character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_')
    }) else {
        return SentenceField::Literal;
    };
    if after_open.as_bytes().get(name.len()) != Some(&b'>') {
        return SentenceField::Literal;
    }
    let Some(first) = name.as_bytes().first() else {
        return SentenceField::Literal;
    };
    if !(*first == b'_' || first.is_ascii_lowercase()) {
        return SentenceField::Literal;
    }
    let field = match name {
        "self" | "super" | "crate" | "_" => Ident::new(name, span),
        _ => Ident::new_raw(name, span),
    };
    SentenceField::Example { field, remaining }
}

fn push_literal(format: &mut String, literal: &str) {
    format.push_str(&literal.replace('{', "{{").replace('}', "}}"));
}
