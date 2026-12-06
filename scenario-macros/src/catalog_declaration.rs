use std::collections::{BTreeMap, btree_map::Entry};

use given_when_then_names::steps::{
    AdditionalStep, AdditionalStepLabel, PhaseSteps, ScenarioSteps, StepPhase,
};
use given_when_then_names::{
    BehaviorId, BehaviorIdRefusal, Tag, is_lower_snake_case, is_rust_path_keyword,
};
use proc_macro2::{Span, TokenStream};
use syn::ext::IdentExt;
use syn::{
    Block, Error, Expr, Ident, LitStr, Macro, Result, Token, Type, braced, bracketed,
    parse::{Parse, ParseStream, Parser},
    punctuated::Punctuated,
};

use crate::catalog_expansion::CATALOG_TEST;
use crate::step_sentence_expansion::{StepSentence, parse_step_sentence};

pub(crate) struct CatalogDeclaration {
    pub(crate) library: TokenStream,
    pub(crate) features: Vec<FeatureDeclaration>,
    pub(crate) matchers: Vec<Type>,
}

pub(crate) struct FeatureDeclaration {
    pub(crate) name: LitStr,
    pub(crate) groups: Vec<ScenarioGroup>,
}

pub(crate) enum ScenarioGroup {
    Feature(ScenarioDeclaration),
    Rule(RuleDeclaration),
}

pub(crate) struct RuleDeclaration {
    pub(crate) name: LitStr,
    pub(crate) scenarios: Vec<ScenarioDeclaration>,
}

pub(crate) struct ScenarioDeclaration {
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

/// What the declaration says between the behavior ID and the sentence: how its written steps
/// run, or that it is still to do.
enum ScenarioMarker {
    Written {
        run: ScenarioRun,
        execution: ScenarioExecution,
    },
    ToDo,
}

pub(crate) struct BehaviorDeclaration {
    id: BehaviorId,
    parent_segments: Vec<String>,
    leaf_segment: String,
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
    pub(crate) key: String,
    pub(crate) span: Span,
    pub(crate) value: Expr,
}

impl Parse for CatalogDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let library;
        bracketed!(library in input);
        let library = library.parse()?;
        let mut features: Vec<FeatureDeclaration> = Vec::new();
        let mut matchers = Vec::new();
        while !input.is_empty() {
            let invocation = read_invocation(input)?;
            if invocation.path.is_ident("matcher") {
                matchers.push(syn::parse2(invocation.tokens)?);
            } else {
                features.push(parse_invocation(invocation, "feature")?);
            }
        }
        if features.is_empty() {
            return Err(input.error("Declare at least one Feature"));
        }
        let mut declared_behaviors = BehaviorTrieNode::empty();
        for feature in &features {
            for group in &feature.groups {
                match group {
                    ScenarioGroup::Feature(scenario) => {
                        declared_behaviors.record(&scenario.behavior)?;
                    }
                    ScenarioGroup::Rule(rule) => {
                        for scenario in &rule.scenarios {
                            declared_behaviors.record(&scenario.behavior)?;
                        }
                    }
                }
            }
        }
        Ok(Self {
            library,
            features,
            matchers,
        })
    }
}

impl Parse for FeatureDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![,]>()?;
        let body;
        braced!(body in input);
        let mut groups = Vec::new();
        while !body.is_empty() {
            let invocation = read_invocation(&body)?;
            if invocation.path.is_ident("rule") {
                groups.push(ScenarioGroup::Rule(syn::parse2(invocation.tokens)?));
            } else {
                groups.push(ScenarioGroup::Feature(parse_invocation(
                    invocation, "scenario",
                )?));
            }
        }
        if groups.is_empty() {
            return Err(body.error("Declare at least one Scenario in a Feature"));
        }
        Ok(Self { name, groups })
    }
}

impl Parse for RuleDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![,]>()?;
        let body;
        braced!(body in input);
        let mut scenarios = Vec::new();
        while !body.is_empty() {
            scenarios.push(parse_named_invocation(&body, "scenario")?);
        }
        if scenarios.is_empty() {
            return Err(body.error("Declare at least one Scenario in a Rule"));
        }
        Ok(Self { name, scenarios })
    }
}

impl Parse for ScenarioDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let field: Ident = input.parse()?;
        if field != "behavior" {
            return Err(Error::new(
                field.span(),
                "Declare the Scenario's behavior ID",
            ));
        }
        input.parse::<Token![=]>()?;
        let behavior = BehaviorDeclaration::parse(&input.parse()?)?;
        input.parse::<Token![,]>()?;
        let tags = parse_tags(input)?;
        let marker = parse_scenario_marker(input)?;
        let sentence = input.parse()?;
        let body = match marker {
            ScenarioMarker::ToDo => {
                if !input.is_empty() {
                    return Err(input.error(
                        "A to-do Scenario has only its sentence; remove todo to write its steps",
                    ));
                }
                ScenarioBody::ToDo
            }
            ScenarioMarker::Written { run, execution } => {
                input.parse::<Token![,]>()?;
                ScenarioBody::Written(Box::new(parse_written_scenario(input, run, execution)?))
            }
        };
        Ok(Self {
            behavior,
            sentence,
            tags,
            body,
        })
    }
}

mod keyword {
    syn::custom_keyword!(and);
    syn::custom_keyword!(but);
    syn::custom_keyword!(skip);
    syn::custom_keyword!(tags);
    syn::custom_keyword!(todo);
}

/// Reads `tags = ["<tag>", ..],` when the declaration has it: at least one tag, each lower snake
/// case and declared once.
fn parse_tags(input: ParseStream<'_>) -> Result<Vec<Tag>> {
    if !input.peek(keyword::tags) {
        return Ok(Vec::new());
    }
    input.parse::<keyword::tags>()?;
    input.parse::<Token![=]>()?;
    let list;
    let brackets = bracketed!(list in input);
    let literals = Punctuated::<LitStr, Token![,]>::parse_terminated(&list)?;
    if literals.is_empty() {
        return Err(Error::new(
            brackets.span.join(),
            "List at least one tag, or leave tags out",
        ));
    }
    input.parse::<Token![,]>()?;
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

/// Reads an optional `skip = "<reason>",` and `async,` for written steps, or `todo,` alone.
fn parse_scenario_marker(input: ParseStream<'_>) -> Result<ScenarioMarker> {
    if input.peek(keyword::todo) {
        input.parse::<keyword::todo>()?;
        input.parse::<Token![,]>()?;
        refuse_repeated_scenario_marker(input)?;
        if input.peek(Token![async]) {
            return Err(input.error("A to-do Scenario has no steps to run asynchronously"));
        }
        return Ok(ScenarioMarker::ToDo);
    }
    let run = parse_scenario_run(input)?;
    refuse_repeated_scenario_marker(input)?;
    let execution = parse_scenario_execution(input)?;
    Ok(ScenarioMarker::Written { run, execution })
}

fn parse_scenario_execution(input: ParseStream<'_>) -> Result<ScenarioExecution> {
    if !input.peek(Token![async]) {
        return Ok(ScenarioExecution::Synchronous);
    }
    let keyword = input.parse()?;
    input.parse::<Token![,]>()?;
    Ok(ScenarioExecution::Async { keyword })
}

fn refuse_repeated_scenario_marker(input: ParseStream<'_>) -> Result<()> {
    if input.peek(keyword::skip) || input.peek(keyword::todo) {
        return Err(input.error(
            "A skipped Scenario has steps and a to-do Scenario has none; declare skip or todo, not both",
        ));
    }
    Ok(())
}

fn parse_scenario_run(input: ParseStream<'_>) -> Result<ScenarioRun> {
    if input.peek(keyword::skip) {
        input.parse::<keyword::skip>()?;
        input.parse::<Token![=]>()?;
        let reason: LitStr = input.parse()?;
        if reason.value().trim().is_empty() {
            return Err(Error::new(
                reason.span(),
                "Give the reason the Scenario is skipped",
            ));
        }
        input.parse::<Token![,]>()?;
        return Ok(ScenarioRun::Skipped { reason });
    }
    Ok(ScenarioRun::Runs)
}

/// Reads the three phases of a scenario, after an optional examples table.
fn parse_written_scenario(
    input: ParseStream<'_>,
    run: ScenarioRun,
    execution: ScenarioExecution,
) -> Result<WrittenScenario> {
    let body;
    braced!(body in input);
    let first = read_invocation(&body)?;
    let start = parse_scenario_start(first, &body)?;
    let given = parse_phase(start.given, &body, StepPhase::Given)?;
    let when = parse_phase(read_invocation(&body)?, &body, StepPhase::When)?;
    let then = parse_phase(read_invocation(&body)?, &body, StepPhase::Then)?;
    if !body.is_empty() {
        return Err(body.error("The Scenario ends after Then and its And or But steps"));
    }
    let steps = ScenarioSteps {
        given,
        when,
        then,
        later: Vec::new(),
    };
    match &start.examples {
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
        steps,
        run,
        execution,
        examples: start.examples,
    })
}

fn parse_phase(
    primary: Macro,
    input: ParseStream<'_>,
    phase: StepPhase,
) -> Result<PhaseSteps<StepDeclaration>> {
    let name = match phase {
        StepPhase::Given => "given",
        StepPhase::When => "when",
        StepPhase::Then => "then",
    };
    let primary = parse_step(primary, name, phase)?;
    let mut additional = Vec::new();
    loop {
        let (label, content);
        if input.peek(keyword::and) {
            label = AdditionalStepLabel::And;
            content = parse_step(read_invocation(input)?, "and", phase)?;
        } else if input.peek(keyword::but) {
            label = AdditionalStepLabel::But;
            content = parse_step(read_invocation(input)?, "but", phase)?;
        } else {
            break;
        }
        additional.push(AdditionalStep { label, content });
    }
    Ok(PhaseSteps {
        primary,
        additional,
    })
}

struct ScenarioStart {
    given: Macro,
    examples: ScenarioExamples,
}

fn parse_scenario_start(first: Macro, body: ParseStream<'_>) -> Result<ScenarioStart> {
    if first.path.is_ident("examples") {
        return Ok(ScenarioStart {
            examples: ScenarioExamples::Table(Box::new(syn::parse2(first.tokens)?)),
            given: read_invocation(body)?,
        });
    }
    Ok(ScenarioStart {
        examples: ScenarioExamples::Single,
        given: first,
    })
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

impl Parse for ExampleTable {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let binding = input.parse()?;
        input.parse::<Token![:]>()?;
        let value_type = input.parse()?;
        input.parse::<Token![,]>()?;
        let body;
        braced!(body in input);
        let rows = Punctuated::<ExampleDeclaration, Token![,]>::parse_terminated(&body)?;
        if rows.is_empty() {
            return Err(body.error("Declare at least one example"));
        }
        let mut keys = BTreeMap::new();
        for row in &rows {
            record_identity(&mut keys, row.key.clone(), row.span, "example key")?;
        }
        Ok(Self {
            binding,
            value_type,
            rows: rows.into_iter().collect(),
        })
    }
}

impl Parse for ExampleDeclaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let raw_key = Ident::parse_any(input)?;
        let span = raw_key.span();
        let key = raw_key.unraw().to_string();
        if !is_lower_snake_case(&key) {
            return Err(Error::new(
                span,
                "Write the example key in lower snake case",
            ));
        }
        if is_rust_path_keyword(&key) {
            return Err(Error::new(
                span,
                format!(
                    "Example key {key:?} is a Rust path keyword; `self`, `super`, and `crate` cannot be example keys"
                ),
            ));
        }
        if key == CATALOG_TEST {
            return Err(Error::new(
                span,
                format!("Example key cannot use reserved catalog test name {CATALOG_TEST:?}"),
            ));
        }
        input.parse::<Token![=>]>()?;
        Ok(Self {
            key,
            span,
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
            BehaviorIdRefusal::PathKeywordSegment { segment, .. } => Error::new(
                span,
                format!(
                    "Behavior ID segment {segment:?} is a Rust path keyword; `self`, `super`, and `crate` cannot be behavior segments"
                ),
            ),
        })?;
        let Some((parent, leaf)) = id.as_str().rsplit_once('.') else {
            return Err(Error::new(
                span,
                "Write the behavior ID as dotted lower snake case, such as checkout.member_discount",
            ));
        };
        if leaf == CATALOG_TEST {
            return Err(Error::new(
                span,
                format!("Behavior ID cannot end with reserved catalog test name {CATALOG_TEST:?}"),
            ));
        }
        let parent_segments = parent.split('.').map(str::to_owned).collect();
        let leaf_segment = leaf.to_owned();
        Ok(Self {
            id,
            parent_segments,
            leaf_segment,
            span,
        })
    }

    pub(crate) fn literal(&self) -> LitStr {
        LitStr::new(self.id.as_str(), self.span)
    }

    pub(crate) fn parent_segments(&self) -> &[String] {
        &self.parent_segments
    }

    pub(crate) fn leaf_segment(&self) -> &str {
        &self.leaf_segment
    }

    pub(crate) fn span(&self) -> Span {
        self.span
    }

    pub(crate) fn all_segments(&self) -> impl Iterator<Item = &str> {
        self.parent_segments
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.leaf_segment.as_str()))
    }
}

#[derive(Clone, Copy)]
struct DeclaredBehavior<'scenario> {
    id: &'scenario str,
    span: Span,
}

struct BehaviorTrieNode<'scenario> {
    declared: Option<DeclaredBehavior<'scenario>>,
    children: BTreeMap<&'scenario str, Self>,
}

impl<'scenario> BehaviorTrieNode<'scenario> {
    fn empty() -> Self {
        Self {
            declared: None,
            children: BTreeMap::new(),
        }
    }

    fn first_declared(&self) -> Option<DeclaredBehavior<'scenario>> {
        if let Some(declared) = self.declared {
            return Some(declared);
        }
        self.children.values().find_map(Self::first_declared)
    }

    fn record(&mut self, behavior: &'scenario BehaviorDeclaration) -> Result<()> {
        let id = behavior.id.as_str();
        let span = behavior.span;
        let mut node = self;
        for segment in behavior.all_segments() {
            if let Some(existing) = node.declared {
                return Err(declaration_conflict(
                    span,
                    format!(
                        "Behavior ID {id:?} collides with prefix behavior ID {:?}; a behavior ID cannot be a prefix of another",
                        existing.id
                    ),
                    existing.span,
                    existing.id,
                ));
            }
            node = node.children.entry(segment).or_insert_with(Self::empty);
        }
        if let Some(existing) = node.declared {
            return Err(declaration_conflict(
                span,
                format!("Duplicate behavior ID {id:?}"),
                existing.span,
                existing.id,
            ));
        }
        if let Some(existing) = node.first_declared() {
            return Err(declaration_conflict(
                span,
                format!(
                    "Behavior ID {id:?} collides with behavior ID {:?}; a behavior ID cannot be a prefix of another",
                    existing.id
                ),
                existing.span,
                existing.id,
            ));
        }
        node.declared = Some(DeclaredBehavior { id, span });
        Ok(())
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
            Err(declaration_conflict(
                location,
                format!("Duplicate {description} {name:?}"),
                *first.get(),
                name,
            ))
        }
    }
}

fn declaration_conflict(
    location: Span,
    message: String,
    first_location: Span,
    first_name: &str,
) -> Error {
    let mut error = Error::new(location, message);
    error.combine(Error::new(
        first_location,
        format!("First declaration of {first_name:?}"),
    ));
    error
}

fn read_invocation(input: ParseStream<'_>) -> Result<Macro> {
    let invocation = input.parse()?;
    input.parse::<Token![;]>()?;
    Ok(invocation)
}

fn parse_named_invocation<T: Parse>(input: ParseStream<'_>, name: &str) -> Result<T> {
    parse_invocation(read_invocation(input)?, name)
}

fn parse_invocation<T: Parse>(invocation: Macro, name: &str) -> Result<T> {
    syn::parse2(named_invocation(invocation, name)?)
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

    use super::{ScenarioBody, ScenarioDeclaration, ScenarioRun};

    const STEPS: &str = r#"{
        given!("A member's cart", { let subtotal = 0; });
        when!("The member checks out", { let paid = subtotal; });
        then!("Store credit pays for part of the order", |check| { assert_eq!(paid, 0); });
    }"#;

    /// The message of the error the scenario's declaration is refused with.
    fn refusal(declaration: &str) -> String {
        match syn::parse_str::<ScenarioDeclaration>(declaration) {
            Ok(_) => panic!("The declaration is refused: {declaration}"),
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
                refusal(&format!(
                    r#"behavior = "checkout.member_discount", "A member checks out", {steps}"#
                )),
                "`<subtotal_cents>` names an example field, and this scenario has no examples"
            );
        }
    }

    #[test]
    fn a_skipped_scenario_keeps_its_reason_and_its_steps() {
        let declaration = format!(
            r#"behavior = "checkout.store_credit", skip = "Waiting on the store credit API", "Store credit pays for part of an order", {STEPS}"#
        );

        let scenario = syn::parse_str::<ScenarioDeclaration>(&declaration)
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
    fn a_to_do_scenario_has_only_its_sentence() {
        let scenario = syn::parse_str::<ScenarioDeclaration>(
            r#"behavior = "checkout.gift_card", todo, "A gift card pays for an order""#,
        )
        .unwrap_or_else(|error| panic!("A to-do scenario is accepted: {error}"));

        assert!(matches!(scenario.body, ScenarioBody::ToDo));
        assert_eq!(scenario.sentence.value(), "A gift card pays for an order");
    }

    #[test]
    fn a_to_do_scenario_with_steps_is_refused() {
        assert_eq!(
            refusal(&format!(
                r#"behavior = "checkout.gift_card", todo, "A gift card pays for an order", {STEPS}"#
            )),
            "A to-do Scenario has only its sentence; remove todo to write its steps"
        );
    }

    #[test]
    fn a_scenario_both_skipped_and_to_do_is_refused_in_either_order() {
        for markers in [
            r#"skip = "Waiting on the API", todo"#,
            r#"todo, skip = "Waiting on the API""#,
        ] {
            assert_eq!(
                refusal(&format!(
                    r#"behavior = "checkout.gift_card", {markers}, "A gift card pays for an order""#
                )),
                "A skipped Scenario has steps and a to-do Scenario has none; declare skip or todo, not both",
                "{markers}"
            );
        }
    }

    #[test]
    fn a_skip_without_a_reason_is_refused() {
        assert_eq!(
            refusal(&format!(
                r#"behavior = "checkout.store_credit", skip = " ", "Store credit pays for part of an order", {STEPS}"#
            )),
            "Give the reason the Scenario is skipped"
        );
    }

    #[test]
    fn a_scenario_keeps_its_tags_in_declaration_order_before_its_skip_reason() {
        let declaration = format!(
            r#"behavior = "checkout.store_credit", tags = ["payments", "slow"], skip = "Waiting on the store credit API", "Store credit pays for part of an order", {STEPS}"#
        );

        let scenario = syn::parse_str::<ScenarioDeclaration>(&declaration)
            .unwrap_or_else(|error| panic!("A tagged scenario is accepted: {error}"));

        let tags: Vec<&str> = scenario.tags.iter().map(Tag::as_str).collect();
        assert_eq!(tags, ["payments", "slow"]);
        assert!(matches!(scenario.body, ScenarioBody::Written(_)));
    }

    #[test]
    fn a_to_do_scenario_can_carry_tags() {
        let scenario = syn::parse_str::<ScenarioDeclaration>(
            r#"behavior = "checkout.gift_card", tags = ["payments"], todo, "A gift card pays for an order""#,
        )
        .unwrap_or_else(|error| panic!("A tagged to-do scenario is accepted: {error}"));

        let tags: Vec<&str> = scenario.tags.iter().map(Tag::as_str).collect();
        assert_eq!(tags, ["payments"]);
        assert!(matches!(scenario.body, ScenarioBody::ToDo));
    }

    #[test]
    fn a_tag_declared_twice_is_refused() {
        assert_eq!(
            refusal(&format!(
                r#"behavior = "checkout.store_credit", tags = ["payments", "payments"], "Store credit pays for part of an order", {STEPS}"#
            )),
            "Duplicate tag \"payments\""
        );
    }

    #[test]
    fn a_tag_not_in_lower_snake_case_is_refused() {
        for tag in ["Payments", "gift-cards", "", "slow_"] {
            assert_eq!(
                refusal(&format!(
                    r#"behavior = "checkout.store_credit", tags = ["payments", "{tag}"], "Store credit pays for part of an order", {STEPS}"#
                )),
                format!("The tag {tag:?} is not lower snake case, such as gift_cards"),
                "{tag:?}"
            );
        }
    }

    #[test]
    fn an_empty_tag_list_is_refused() {
        assert_eq!(
            refusal(&format!(
                r#"behavior = "checkout.store_credit", tags = [], "Store credit pays for part of an order", {STEPS}"#
            )),
            "List at least one tag, or leave tags out"
        );
    }
}
