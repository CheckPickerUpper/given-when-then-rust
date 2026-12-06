use std::collections::{BTreeMap, btree_map::Entry};
use std::iter::Peekable;

use given_when_then_names::steps::{
    AdditionalStep, AdditionalStepLabel, PhaseSteps, ScenarioSteps, StepPhase,
};
use given_when_then_names::{
    BehaviorId, BehaviorIdRefusal, Tag, is_lower_snake_case, is_rust_path_keyword,
};
use proc_macro2::{Span, TokenStream};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{
    AttrStyle, Attribute, Block, Error, Expr, ExprLit, FnArg, Ident, Item, ItemFn, Lit, LitStr,
    Macro, MacroDelimiter, Meta, Pat, Result, ReturnType, Stmt, Token, Type, braced, bracketed,
    parse::{Parse, ParseStream, Parser},
    punctuated::Punctuated,
};

use crate::catalog_declaration::is_outer_named_attribute;
use crate::catalog_expansion::CATALOG_TEST;
use crate::step_sentence_expansion::{StepSentence, parse_step_sentence};

pub(crate) struct ScenarioDeclaration {
    pub(crate) cfg_attributes: Vec<Attribute>,
    pub(crate) behavior: BehaviorDeclaration,
    pub(crate) sentence: LitStr,
    pub(crate) tags: Vec<Tag>,
    pub(crate) body: ScenarioBody,
}

/// A scenario with its steps written, or one still to do, which has only its sentence.
pub(crate) enum ScenarioBody {
    Written(Box<WrittenScenario>),
    ToDo,
}

pub(crate) struct WrittenScenario {
    pub(crate) fn_name: Ident,
    pub(crate) test_attributes: Vec<Attribute>,
    pub(crate) prelude_items: Vec<Item>,
    pub(crate) steps: ScenarioSteps<StepDeclaration>,
    pub(crate) run: ScenarioRun,
    pub(crate) execution: ScenarioExecution,
    pub(crate) examples: ScenarioExamples,
}

/// Whether a written scenario's native tests run, or are ignored with the author's reason.
pub(crate) enum ScenarioRun {
    Runs,
    Skipped { reason: LitStr },
}

pub(crate) enum ScenarioExecution {
    Synchronous,
    Async { keyword: Token![async] },
}

pub(crate) struct BehaviorDeclaration {
    id: BehaviorId,
    span: Span,
}

pub(crate) struct StepDeclaration {
    pub(crate) sentence: StepSentence,
    pub(crate) body: StepBody,
}

pub(crate) enum StepBody {
    Action(Block),
    Check { binding: Ident, block: Block },
}

pub(crate) enum ScenarioExamples {
    Single,
    Table(Box<ExampleTable>),
}

pub(crate) struct ExampleTable {
    pub(crate) binding: Ident,
    pub(crate) value_type: Type,
    pub(crate) rows: Vec<ExampleDeclaration>,
}

pub(crate) struct ExampleDeclaration {
    pub(crate) key: Ident,
    pub(crate) key_name: String,
    pub(crate) value: Expr,
}

enum ParameterKind {
    None,
    ExampleRow {
        binding: Ident,
        value_type: Box<Type>,
    },
}

struct ScenarioArguments {
    behavior: BehaviorDeclaration,
    sentence: LitStr,
    tags: Vec<Tag>,
    todo: bool,
}

struct FunctionAttributes {
    ignore: Option<(Span, LitStr)>,
    cfg_attributes: Vec<Attribute>,
    test_attributes: Vec<Attribute>,
}

pub(crate) fn parse_scenario_declaration(
    scenario_attribute: &Attribute,
    function: ItemFn,
) -> Result<ScenarioDeclaration> {
    let arguments = scenario_attribute.parse_args_with(parse_scenario_arguments)?;
    let attributes = partition_function_attributes(function.attrs)?;
    validate_scenario_signature(&function.sig)?;

    if arguments.todo {
        if let Some((ignore_span, _)) = attributes.ignore {
            return Err(Error::new(
                ignore_span,
                "A skipped Scenario has steps and a to-do Scenario has none; declare #[ignore = \"...\"] or todo, not both",
            ));
        }
        if let Some(async_keyword) = function.sig.asyncness {
            return Err(Error::new(
                async_keyword.span(),
                "A to-do Scenario has no steps to run asynchronously",
            ));
        }
        if !function.sig.inputs.is_empty() {
            return Err(Error::new_spanned(
                &function.sig.inputs,
                "A to-do Scenario cannot take parameters",
            ));
        }
        if let Some(first_statement) = function.block.stmts.first() {
            return Err(Error::new_spanned(
                first_statement,
                "A to-do Scenario has an empty body; remove todo to write its steps",
            ));
        }
        return Ok(ScenarioDeclaration {
            cfg_attributes: attributes.cfg_attributes,
            behavior: arguments.behavior,
            sentence: arguments.sentence,
            tags: arguments.tags,
            body: ScenarioBody::ToDo,
        });
    }

    if function.sig.ident.unraw() == CATALOG_TEST {
        return Err(Error::new(
            function.sig.ident.span(),
            format!(
                "Rename this scenario function; `{CATALOG_TEST}` is reserved for the generated catalog test"
            ),
        ));
    }
    let run = match attributes.ignore {
        Some((_, reason)) => ScenarioRun::Skipped { reason },
        None => ScenarioRun::Runs,
    };
    let execution = match function.sig.asyncness {
        Some(keyword) => ScenarioExecution::Async { keyword },
        None => ScenarioExecution::Synchronous,
    };
    let parameter = parse_scenario_parameter(function.sig.inputs)?;
    let written = parse_written_scenario(
        function.sig.ident,
        attributes.test_attributes,
        parameter,
        *function.block,
        run,
        execution,
    )?;
    Ok(ScenarioDeclaration {
        cfg_attributes: attributes.cfg_attributes,
        behavior: arguments.behavior,
        sentence: arguments.sentence,
        tags: arguments.tags,
        body: ScenarioBody::Written(Box::new(written)),
    })
}

pub(crate) fn record_behavior_id(
    ids: &mut BTreeMap<String, Span>,
    scenario: &ScenarioDeclaration,
) -> Result<()> {
    let behavior = &scenario.behavior;
    record_identity(
        ids,
        behavior.id.as_str().to_owned(),
        behavior.span,
        "behavior ID",
    )
}

fn validate_scenario_signature(signature: &syn::Signature) -> Result<()> {
    if let Some(constness) = signature.constness {
        return Err(Error::new(
            constness.span(),
            "A #[scenario] function cannot be const",
        ));
    }
    match &signature.safety {
        syn::Safety::Default => {}
        syn::Safety::Unsafe(keyword) => {
            return Err(Error::new(
                keyword.span(),
                "A #[scenario] function cannot be unsafe",
            ));
        }
        syn::Safety::Safe(keyword) => {
            return Err(Error::new(
                keyword.span(),
                "A #[scenario] function cannot declare safe",
            ));
        }
    }
    if let Some(abi) = &signature.abi {
        return Err(Error::new_spanned(
            abi,
            "A #[scenario] function cannot have an extern ABI",
        ));
    }
    if !signature.generics.params.is_empty() || signature.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &signature.generics,
            "A #[scenario] function cannot have generic parameters",
        ));
    }
    if let Some(variadic) = &signature.variadic {
        return Err(Error::new_spanned(
            variadic,
            "A #[scenario] function cannot be variadic",
        ));
    }
    match &signature.output {
        ReturnType::Default => Ok(()),
        ReturnType::Type(_, return_type) => Err(Error::new_spanned(
            return_type,
            "A #[scenario] function does not declare a return type",
        )),
    }
}

fn parse_scenario_parameter(inputs: Punctuated<FnArg, Token![,]>) -> Result<ParameterKind> {
    let mut arguments = inputs.into_iter();
    let Some(first) = arguments.next() else {
        return Ok(ParameterKind::None);
    };
    if let Some(second) = arguments.next() {
        return Err(Error::new_spanned(
            second,
            "A #[scenario] function takes at most one example row parameter, such as `row: &HealingCase`",
        ));
    }
    let FnArg::Typed(typed) = first else {
        return Err(Error::new_spanned(
            first,
            "Take the example row by shared reference, such as `row: &HealingCase`",
        ));
    };
    if let Some(attribute) = typed.attrs.first() {
        return Err(Error::new_spanned(
            attribute,
            "Example row parameters do not accept attributes",
        ));
    }
    let Pat::Ident(pattern) = *typed.pat else {
        return Err(Error::new_spanned(
            typed.pat,
            "Name the example row parameter with an identifier, such as `row: &HealingCase`",
        ));
    };
    if pattern.by_ref.is_some() || pattern.mutability.is_some() || pattern.subpat.is_some() {
        return Err(Error::new_spanned(
            pattern,
            "Name the example row parameter with an identifier, such as `row: &HealingCase`",
        ));
    }
    let Type::Reference(reference) = *typed.ty else {
        return Err(Error::new_spanned(
            typed.ty,
            "Take the example row by shared reference, such as `row: &HealingCase`",
        ));
    };
    if reference.lifetime.is_some() || reference.mutability.is_some() {
        return Err(Error::new_spanned(
            reference,
            "Take the example row by shared reference, such as `row: &HealingCase`",
        ));
    }
    Ok(ParameterKind::ExampleRow {
        binding: pattern.ident,
        value_type: reference.elem,
    })
}

fn parse_scenario_arguments(input: ParseStream<'_>) -> Result<ScenarioArguments> {
    let mut behavior: Option<BehaviorDeclaration> = None;
    let mut sentence: Option<LitStr> = None;
    let mut tags = Vec::new();
    let mut todo = false;

    while !input.is_empty() {
        if input.peek(LitStr) {
            let literal: LitStr = input.parse()?;
            if sentence.is_some() {
                return Err(Error::new(literal.span(), "Duplicate scenario sentence"));
            }
            sentence = Some(literal);
        } else if input.peek(Token![async]) {
            let keyword: Token![async] = input.parse()?;
            return Err(Error::new(
                keyword.span(),
                "Put `async` on the scenario `fn` instead of inside #[scenario(...)]",
            ));
        } else {
            let key = Ident::parse_any(input)?;
            match key.to_string().as_str() {
                "behavior" => {
                    if behavior.is_some() {
                        return Err(Error::new(key.span(), "Duplicate behavior ID"));
                    }
                    input.parse::<Token![=]>()?;
                    let literal: LitStr = input.parse()?;
                    behavior = Some(BehaviorDeclaration::parse(&literal)?);
                }
                "tags" => {
                    if !tags.is_empty() {
                        return Err(Error::new(key.span(), "Duplicate tags list"));
                    }
                    input.parse::<Token![=]>()?;
                    tags = parse_tag_list(input)?;
                }
                "todo" => {
                    if todo {
                        return Err(Error::new(key.span(), "Duplicate todo marker"));
                    }
                    todo = true;
                }
                "skip" => {
                    return Err(Error::new(
                        key.span(),
                        "Use #[ignore = \"...\"] on the scenario function instead of skip = \"...\"",
                    ));
                }
                _ => {
                    return Err(Error::new(
                        key.span(),
                        "Unknown #[scenario] argument; expected behavior = \"...\", tags = [...], todo, or the scenario sentence",
                    ));
                }
            }
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }

    let Some(behavior) = behavior else {
        return Err(input.error("Declare the Scenario's behavior ID"));
    };
    let Some(sentence) = sentence else {
        return Err(input.error("Declare the Scenario's sentence"));
    };
    Ok(ScenarioArguments {
        behavior,
        sentence,
        tags,
        todo,
    })
}

fn parse_tag_list(input: ParseStream<'_>) -> Result<Vec<Tag>> {
    let list;
    let brackets = bracketed!(list in input);
    let literals = Punctuated::<LitStr, Token![,]>::parse_terminated(&list)?;
    if literals.is_empty() {
        return Err(Error::new(
            brackets.span.join(),
            "List at least one tag, or leave tags out",
        ));
    }
    let mut declared = BTreeMap::new();
    literals
        .into_iter()
        .map(|literal| {
            let tag = Tag::try_from(literal.value())
                .map_err(|refusal| Error::new(literal.span(), refusal))?;
            record_identity(
                &mut declared,
                tag.as_str().to_owned(),
                literal.span(),
                "tag",
            )?;
            Ok(tag)
        })
        .collect()
}

fn partition_function_attributes(attributes: Vec<Attribute>) -> Result<FunctionAttributes> {
    let mut ignore: Option<(Span, LitStr)> = None;
    let mut cfg_attributes = Vec::new();
    let mut test_attributes = Vec::new();
    for attribute in attributes {
        if matches!(attribute.style, AttrStyle::Inner(_)) {
            return Err(Error::new_spanned(
                attribute,
                "Place attributes outside the #[scenario] function",
            ));
        }
        if is_outer_named_attribute(&attribute, "scenario") {
            continue;
        }
        if is_outer_named_attribute(&attribute, "test") {
            return Err(Error::new_spanned(
                attribute,
                "Remove #[test]; #[scenario] generates the test",
            ));
        }
        if is_outer_named_attribute(&attribute, "ignore") {
            if ignore.is_some() {
                return Err(Error::new_spanned(
                    attribute,
                    "Declare #[ignore = \"...\"] at most once on a scenario",
                ));
            }
            let reason = parse_ignore_reason(&attribute)?;
            ignore = Some((attribute.span(), reason));
            continue;
        }
        if is_outer_named_attribute(&attribute, "cfg") {
            cfg_attributes.push(attribute);
            continue;
        }
        test_attributes.push(attribute);
    }
    Ok(FunctionAttributes {
        ignore,
        cfg_attributes,
        test_attributes,
    })
}

fn parse_ignore_reason(attribute: &Attribute) -> Result<LitStr> {
    const MESSAGE: &str =
        "Give a reason in #[ignore = \"...\"] so the report explains why the scenario is skipped";
    let Meta::NameValue(name_value) = &attribute.meta else {
        return Err(Error::new_spanned(attribute, MESSAGE));
    };
    let Expr::Lit(ExprLit {
        attrs,
        lit: Lit::Str(reason),
    }) = &name_value.value
    else {
        return Err(Error::new_spanned(&name_value.value, MESSAGE));
    };
    if !attrs.is_empty() || reason.value().trim().is_empty() {
        return Err(Error::new(reason.span(), MESSAGE));
    }
    Ok(reason.clone())
}

fn parse_written_scenario(
    fn_name: Ident,
    test_attributes: Vec<Attribute>,
    parameter: ParameterKind,
    block: Block,
    run: ScenarioRun,
    execution: ScenarioExecution,
) -> Result<WrittenScenario> {
    let block_span = block.brace_token.span.close();
    let mut statements = block.stmts.into_iter().peekable();
    let mut prelude_items = Vec::new();

    let examples = match parameter {
        ParameterKind::ExampleRow {
            binding,
            value_type,
        } => {
            let Some(first) = statements.next() else {
                return Err(Error::new(
                    block_span,
                    "Declare `examples! { key => value, ... }` as the first statement of a parameterized scenario",
                ));
            };
            let invocation = take_step_macro(
                first,
                "Declare `examples! { key => value, ... }` as the first statement of a parameterized scenario",
            )?;
            if !invocation.path.is_ident("examples") {
                return Err(Error::new_spanned(
                    invocation.path,
                    "Declare `examples! { key => value, ... }` as the first statement of a parameterized scenario",
                ));
            }
            let rows = parse_example_rows(invocation)?;
            collect_prelude_items(&mut statements, &mut prelude_items);
            ScenarioExamples::Table(Box::new(ExampleTable {
                binding,
                value_type: *value_type,
                rows,
            }))
        }
        ParameterKind::None => {
            collect_prelude_items(&mut statements, &mut prelude_items);
            if let Some(next) = statements.peek()
                && statement_macro_is(next, "examples")
            {
                return Err(Error::new_spanned(
                    next,
                    "Add an example row parameter to the scenario function, such as `fn name(row: &RowType)`",
                ));
            }
            ScenarioExamples::Single
        }
    };

    let given = parse_phase(&mut statements, block_span, StepPhase::Given)?;
    let when = parse_phase(&mut statements, block_span, StepPhase::When)?;
    let then = parse_phase(&mut statements, block_span, StepPhase::Then)?;
    if let Some(extra) = statements.next() {
        return Err(Error::new_spanned(
            extra,
            "The Scenario ends after Then and its And or But steps",
        ));
    }

    let steps = ScenarioSteps {
        given,
        when,
        then,
        later: Vec::new(),
    };
    match &examples {
        ScenarioExamples::Single => {
            for step in steps.ordered() {
                let sentence = &step.content.sentence;
                if let Some(field) = sentence.fields.first() {
                    return Err(Error::new(
                        sentence.literal.span(),
                        format!(
                            "`<{}>` names an example field, and this scenario has no examples",
                            field.unraw()
                        ),
                    ));
                }
            }
        }
        ScenarioExamples::Table(_) => {}
    }

    Ok(WrittenScenario {
        fn_name,
        test_attributes,
        prelude_items,
        steps,
        run,
        execution,
        examples,
    })
}

fn collect_prelude_items(
    statements: &mut Peekable<std::vec::IntoIter<Stmt>>,
    prelude_items: &mut Vec<Item>,
) {
    while let Some(Stmt::Item(_)) = statements.peek() {
        if let Some(Stmt::Item(item)) = statements.next() {
            prelude_items.push(item);
        }
    }
}

fn parse_phase(
    statements: &mut Peekable<std::vec::IntoIter<Stmt>>,
    block_span: Span,
    phase: StepPhase,
) -> Result<PhaseSteps<StepDeclaration>> {
    let name = match phase {
        StepPhase::Given => "given",
        StepPhase::When => "when",
        StepPhase::Then => "then",
    };
    let expected = format!("Expected {name}!(...)");
    let Some(statement) = statements.next() else {
        return Err(Error::new(block_span, expected));
    };
    let primary = parse_step(take_step_macro(statement, &expected)?, name, phase)?;
    let mut additional = Vec::new();
    loop {
        let label = match statements.peek() {
            Some(statement) if statement_macro_is(statement, "and") => AdditionalStepLabel::And,
            Some(statement) if statement_macro_is(statement, "but") => AdditionalStepLabel::But,
            _ => break,
        };
        let Some(statement) = statements.next() else {
            break;
        };
        let label_name = match label {
            AdditionalStepLabel::And => "and",
            AdditionalStepLabel::But => "but",
        };
        let content = parse_step(
            take_step_macro(statement, &format!("Expected {label_name}!(...)"))?,
            label_name,
            phase,
        )?;
        additional.push(AdditionalStep { label, content });
    }
    Ok(PhaseSteps {
        primary,
        additional,
    })
}

fn take_step_macro(statement: Stmt, expected: &str) -> Result<Macro> {
    match statement {
        Stmt::Macro(statement_macro) => {
            if let Some(attribute) = statement_macro.attrs.first() {
                return Err(Error::new_spanned(
                    attribute,
                    "Step macros do not accept attributes",
                ));
            }
            Ok(statement_macro.mac)
        }
        Stmt::Expr(Expr::Macro(expression_macro), None) => {
            if let Some(attribute) = expression_macro.attrs.first() {
                return Err(Error::new_spanned(
                    attribute,
                    "Step macros do not accept attributes",
                ));
            }
            Ok(expression_macro.mac)
        }
        other @ (Stmt::Local(_) | Stmt::Item(_) | Stmt::Expr(..)) => {
            Err(Error::new_spanned(other, expected))
        }
    }
}

fn statement_macro_is(statement: &Stmt, name: &str) -> bool {
    match statement {
        Stmt::Macro(statement_macro) => statement_macro.mac.path.is_ident(name),
        Stmt::Expr(Expr::Macro(expression_macro), None) => expression_macro.mac.path.is_ident(name),
        Stmt::Local(_) | Stmt::Item(_) | Stmt::Expr(_, _) => false,
    }
}

fn parse_step(invocation: Macro, name: &str, phase: StepPhase) -> Result<StepDeclaration> {
    let parse = |input: ParseStream<'_>| {
        let sentence = parse_step_sentence(input.parse()?);
        input.parse::<Token![,]>()?;
        let body = match phase {
            StepPhase::Given | StepPhase::When => StepBody::Action(input.parse()?),
            StepPhase::Then => {
                if !input.peek(Token![|]) {
                    return Err(
                        input.error(format!("Write `{name}!(sentence, |check| {{ ... }})`"))
                    );
                }
                input.parse::<Token![|]>()?;
                let binding = input.parse()?;
                input.parse::<Token![|]>()?;
                let block = input.parse()?;
                StepBody::Check { binding, block }
            }
        };
        Ok(StepDeclaration { sentence, body })
    };
    parse.parse2(named_invocation(invocation, name)?)
}

fn parse_example_rows(invocation: Macro) -> Result<Vec<ExampleDeclaration>> {
    let tokens = match invocation.delimiter {
        MacroDelimiter::Brace(_) => invocation.tokens,
        MacroDelimiter::Paren(_) => {
            let unwrap_braces = |input: ParseStream<'_>| {
                let body;
                braced!(body in input);
                let tokens: TokenStream = body.parse()?;
                if !input.is_empty() {
                    return Err(input.error("Write `examples! { key => value, ... }`"));
                }
                Ok(tokens)
            };
            unwrap_braces.parse2(invocation.tokens)?
        }
        MacroDelimiter::Bracket(_) => {
            return Err(Error::new_spanned(
                invocation,
                "Write `examples! { key => value, ... }`",
            ));
        }
    };
    let span = invocation.path.span();
    let parse_rows = |input: ParseStream<'_>| {
        let rows = Punctuated::<ExampleDeclaration, Token![,]>::parse_terminated(input)?;
        if rows.is_empty() {
            return Err(Error::new(span, "Declare at least one example"));
        }
        let mut keys = BTreeMap::new();
        for row in &rows {
            record_identity(
                &mut keys,
                row.key_name.clone(),
                row.key.span(),
                "example key",
            )?;
        }
        Ok(rows.into_iter().collect())
    };
    parse_rows.parse2(tokens)
}

impl Parse for ExampleDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let raw_key = Ident::parse_any(input)?;
        let key_name = raw_key.unraw().to_string();
        if is_rust_path_keyword(&key_name) || key_name == "Self" {
            return Err(Error::new(
                raw_key.span(),
                "The example key cannot be `self`, `super`, `crate`, or `Self`",
            ));
        }
        if key_name == CATALOG_TEST {
            return Err(Error::new(
                raw_key.span(),
                format!("`{CATALOG_TEST}` is reserved for the generated catalog test"),
            ));
        }
        if !is_lower_snake_case(&key_name) {
            return Err(Error::new(
                raw_key.span(),
                "Write the example key in lower snake case",
            ));
        }
        let key = Ident::new_raw(&key_name, raw_key.span());
        input.parse::<Token![=>]>()?;
        Ok(Self {
            key,
            key_name,
            value: input.parse()?,
        })
    }
}

impl BehaviorDeclaration {
    fn parse(literal: &LitStr) -> Result<Self> {
        let span = literal.span();
        let id = BehaviorId::try_from(literal.value()).map_err(|refusal| match refusal {
            BehaviorIdRefusal::NotDottedLowerSnakeCase { .. } => Error::new(
                span,
                "Write the behavior ID as dotted lower snake case, such as checkout.member_discount",
            ),
            BehaviorIdRefusal::PathKeywordSegment { .. } => Error::new(span, refusal),
        })?;
        Ok(Self { id, span })
    }

    pub(crate) fn literal(&self) -> LitStr {
        LitStr::new(self.id.as_str(), self.span)
    }
}

fn record_identity(
    identities: &mut BTreeMap<String, Span>,
    identity: String,
    location: Span,
    description: &str,
) -> Result<()> {
    match identities.entry(identity) {
        Entry::Vacant(declaration) => {
            declaration.insert(location);
            Ok(())
        }
        Entry::Occupied(first) => {
            let name = first.key();
            let mut error = Error::new(location, format!("Duplicate {description} {name:?}"));
            error.combine(Error::new(
                *first.get(),
                format!("First declaration of {name:?}"),
            ));
            Err(error)
        }
    }
}

fn named_invocation(invocation: Macro, name: &str) -> Result<TokenStream> {
    if !invocation.path.is_ident(name) {
        return Err(Error::new_spanned(
            invocation.path,
            format!("Expected {name}!(...)"),
        ));
    }
    Ok(invocation.tokens)
}

#[cfg(test)]
mod tests {
    use given_when_then_names::Tag;
    use syn::ItemMod;

    use crate::catalog_declaration::{FeatureAttributes, FeatureMember, parse_feature_declaration};

    use super::{ScenarioBody, ScenarioDeclaration, ScenarioRun};

    const STEPS: &str = r#"{
        given!("A member's cart", { let subtotal = 0; });
        when!("The member checks out", { let paid = subtotal; });
        then!("Store credit pays for part of the order", |check| { assert_eq!(paid, 0); });
    }"#;

    fn parse_single_scenario(function: &str) -> syn::Result<ScenarioDeclaration> {
        let attributes: FeatureAttributes = syn::parse_str(r#""Checkout""#)?;
        let module: ItemMod = syn::parse_str(&format!("mod checkout {{ {function} }}"))?;
        let feature = parse_feature_declaration(attributes, module)?;
        let [FeatureMember::Scenario(scenario)]: [FeatureMember; 1] = feature
            .members
            .try_into()
            .unwrap_or_else(|_| panic!("Expected one scenario member"))
        else {
            panic!("Expected a scenario member");
        };
        Ok(*scenario)
    }

    fn scenario_refusal(function: &str) -> String {
        match parse_single_scenario(function) {
            Ok(_) => panic!("The scenario is refused:\n{function}"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn an_example_field_in_a_step_without_examples_is_refused() {
        for sentence in [
            "A member's cart",
            "The member checks out",
            "Store credit pays for part of the order",
        ] {
            let steps = STEPS.replace(sentence, "A member adds <subtotal_cents> cents");
            assert_eq!(
                scenario_refusal(&format!(
                    r#"#[scenario(behavior = "checkout.member_discount", "A member checks out")]
                    fn member_discount() {steps}"#
                )),
                "`<subtotal_cents>` names an example field, and this scenario has no examples"
            );
        }
    }

    #[test]
    fn a_skipped_scenario_reads_its_reason_from_ignore_attribute() {
        let scenario = parse_single_scenario(&format!(
            r#"#[scenario(behavior = "checkout.store_credit", "Store credit pays for part of an order")]
            #[ignore = "Waiting on the store credit API"]
            fn store_credit() {STEPS}"#
        ))
        .unwrap_or_else(|error| panic!("A skipped scenario is accepted: {error}"));

        let ScenarioBody::Written(written) = scenario.body else {
            panic!("A skipped scenario has its steps");
        };
        let ScenarioRun::Skipped { reason } = written.run else {
            panic!("The scenario is skipped");
        };
        assert_eq!(reason.value(), "Waiting on the store credit API");
    }

    #[test]
    fn bare_or_blank_ignore_attribute_is_refused() {
        for ignore in ["#[ignore]", r#"#[ignore = ""]"#, r#"#[ignore = "   "]"#] {
            assert_eq!(
                scenario_refusal(&format!(
                    r#"#[scenario(behavior = "checkout.store_credit", "Store credit pays for part of an order")]
                    {ignore}
                    fn store_credit() {STEPS}"#
                )),
                "Give a reason in #[ignore = \"...\"] so the report explains why the scenario is skipped",
                "{ignore}"
            );
        }
    }

    #[test]
    fn a_to_do_scenario_has_an_empty_body() {
        let scenario = parse_single_scenario(
            r#"#[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
            fn gift_card() {}"#,
        )
        .unwrap_or_else(|error| panic!("A to-do scenario is accepted: {error}"));

        assert!(matches!(scenario.body, ScenarioBody::ToDo));
        assert_eq!(scenario.sentence.value(), "A gift card pays for an order");
    }

    #[test]
    fn a_to_do_scenario_with_body_async_ignore_or_params_is_refused() {
        assert_eq!(
            scenario_refusal(&format!(
                r#"#[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
                fn gift_card() {STEPS}"#
            )),
            "A to-do Scenario has an empty body; remove todo to write its steps"
        );
        assert_eq!(
            scenario_refusal(
                r#"#[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
                async fn gift_card() {}"#
            ),
            "A to-do Scenario has no steps to run asynchronously"
        );
        assert_eq!(
            scenario_refusal(
                r#"#[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
                #[ignore = "Waiting on the API"]
                fn gift_card() {}"#
            ),
            "A skipped Scenario has steps and a to-do Scenario has none; declare #[ignore = \"...\"] or todo, not both"
        );
        assert_eq!(
            scenario_refusal(
                r#"#[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
                fn gift_card(row: &Case) {}"#
            ),
            "A to-do Scenario cannot take parameters"
        );
    }

    #[test]
    fn example_row_parameter_must_be_shared_reference() {
        for signature in [
            "fn discount(row: DiscountCase)",
            "fn discount(row: &mut DiscountCase)",
            "fn discount(row: &'static DiscountCase)",
        ] {
            assert_eq!(
                scenario_refusal(&format!(
                    r#"#[scenario(behavior = "checkout.discount", "Applies discount")]
                    {signature} {{
                        examples! {{ standard => DiscountCase }}
                        given!("A cart", {{}});
                        when!("Checkout", {{}});
                        then!("Discount", |check| {{ let _ = row; }});
                    }}"#
                )),
                "Take the example row by shared reference, such as `row: &HealingCase`",
                "{signature}"
            );
        }
    }

    #[test]
    fn examples_in_zero_parameter_scenario_is_refused() {
        assert_eq!(
            scenario_refusal(
                r#"#[scenario(behavior = "checkout.discount", "Applies discount")]
                fn discount() {
                    examples! { standard => 1 }
                    given!("A cart", {});
                    when!("Checkout", {});
                    then!("Discount", |check| {});
                }"#
            ),
            "Add an example row parameter to the scenario function, such as `fn name(row: &RowType)`"
        );
    }

    #[test]
    fn a_scenario_keeps_its_tags_in_declaration_order() {
        let scenario = parse_single_scenario(&format!(
            r#"#[scenario(behavior = "checkout.store_credit", tags = ["payments", "slow"], "Store credit pays for part of an order")]
            #[ignore = "Waiting on the store credit API"]
            fn store_credit() {STEPS}"#
        ))
        .unwrap_or_else(|error| panic!("A tagged scenario is accepted: {error}"));

        let tags: Vec<&str> = scenario.tags.iter().map(Tag::as_str).collect();
        assert_eq!(tags, ["payments", "slow"]);
        assert!(matches!(scenario.body, ScenarioBody::Written(_)));
    }

    #[test]
    fn a_to_do_scenario_can_carry_tags() {
        let scenario = parse_single_scenario(
            r#"#[scenario(behavior = "checkout.gift_card", tags = ["payments"], todo, "A gift card pays for an order")]
            fn gift_card() {}"#,
        )
        .unwrap_or_else(|error| panic!("A tagged to-do scenario is accepted: {error}"));

        let tags: Vec<&str> = scenario.tags.iter().map(Tag::as_str).collect();
        assert_eq!(tags, ["payments"]);
        assert!(matches!(scenario.body, ScenarioBody::ToDo));
    }

    #[test]
    fn a_tag_declared_twice_is_refused() {
        assert_eq!(
            scenario_refusal(&format!(
                r#"#[scenario(behavior = "checkout.store_credit", tags = ["payments", "payments"], "Store credit pays for part of an order")]
                fn store_credit() {STEPS}"#
            )),
            "Duplicate tag \"payments\""
        );
    }

    #[test]
    fn a_tag_not_in_lower_snake_case_is_refused() {
        for tag in ["Payments", "gift-cards", "", "slow_"] {
            assert_eq!(
                scenario_refusal(&format!(
                    r#"#[scenario(behavior = "checkout.store_credit", tags = ["payments", "{tag}"], "Store credit pays for part of an order")]
                    fn store_credit() {STEPS}"#
                )),
                format!("The tag {tag:?} is not lower snake case, such as gift_cards"),
                "{tag:?}"
            );
        }
    }

    #[test]
    fn an_empty_tag_list_is_refused() {
        assert_eq!(
            scenario_refusal(&format!(
                r#"#[scenario(behavior = "checkout.store_credit", tags = [], "Store credit pays for part of an order")]
                fn store_credit() {STEPS}"#
            )),
            "List at least one tag, or leave tags out"
        );
    }
}
