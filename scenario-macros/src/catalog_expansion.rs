use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use given_when_then_names::Tag;
use given_when_then_names::steps::{
    AdditionalStepLabel, PhaseSteps, RecordedStep, RecordedStepPosition, ScenarioSteps, StepPhase,
};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Block, LitStr, Stmt};

use crate::catalog_declaration::{
    BehaviorDeclaration, CatalogDeclaration, ExampleDeclaration, ExampleTable, ScenarioBody,
    ScenarioDeclaration, ScenarioExamples, ScenarioExecution, ScenarioGroup, ScenarioRun, StepBody,
    StepDeclaration, WrittenScenario,
};
use crate::step_matcher_checks::{ExpandedStep, check_matcher_spellings};
use crate::step_sentence_expansion::{StepSentence, expand_step_sentence};

/// The name of the ignored test that saves a module's catalog.
pub(crate) const CATALOG_TEST: &str = "given_when_then_catalog";

pub(crate) fn expand_catalog(declaration: &CatalogDeclaration) -> TokenStream {
    let library = &declaration.library;
    let catalog_test = Ident::new(CATALOG_TEST, Span::call_site());
    let matchers = declaration.matchers.iter().map(|matcher| {
        let position = quote_spanned!(matcher.span()=> #library::panic_location::SourcePosition {
            file: ::std::convert::From::from(::core::file!()),
            line: ::core::line!(),
            column: ::core::column!(),
        });
        quote!(#library::scenario_catalog::register_matcher::<#matcher>(#position))
    });
    let mut expanded = ExpandedCases::new();
    let features: Vec<_> = declaration
        .features
        .iter()
        .map(|feature| {
            let name = &feature.name;
            let sections: Vec<_> = feature
                .groups
                .iter()
                .map(|group| match group {
                    ScenarioGroup::Feature(scenario) => {
                        let entry = expand_scenario(library, scenario, &mut expanded);
                        quote!(#library::scenario_catalog::FeatureSection::Scenario { scenario: #entry })
                    }
                    ScenarioGroup::Rule(rule) => {
                        let name = &rule.name;
                        let entries: Vec<_> = rule
                            .scenarios
                            .iter()
                            .map(|scenario| expand_scenario(library, scenario, &mut expanded))
                            .collect();
                        quote!(#library::scenario_catalog::FeatureSection::Rule {
                            name: #name.to_owned(),
                            scenarios: ::std::vec![#(#entries),*],
                        })
                    }
                })
                .collect();
            quote!(#library::scenario_catalog::Feature {
                name: #name.to_owned(),
                sections: ::std::vec![#(#sections),*],
            })
        })
        .collect();
    let case_items = &expanded.case_items;
    let nested_modules = expand_root_modules(library, &expanded.module_tree);
    let leaf_name_probes = expand_leaf_name_probes(&expanded.leaf_names);
    quote! {
        #(#case_items)*
        #nested_modules
        #leaf_name_probes

        #[cfg(test)]
        fn scenario_catalog(
        ) -> ::std::result::Result<#library::scenario_catalog::ScenarioCatalog, #library::CatalogRefusal> {
            ::std::result::Result::Ok(#library::scenario_catalog::ScenarioCatalog {
                features: ::std::vec![#(#features),*],
                matchers: ::std::vec![#(#matchers),*],
            })
        }

        #[test]
        #[ignore = "cargo given-when-then runs this test to read the scenario catalog"]
        fn #catalog_test(
        ) -> ::std::result::Result<(), #library::scenario_catalog::CatalogRecordRefusal> {
            #library::scenario_catalog::record_catalog(::std::module_path!(), scenario_catalog())
        }
    }
}

struct ExpandedCases {
    case_items: Vec<TokenStream>,
    module_tree: ModuleNode,
    leaf_names: BTreeMap<String, Span>,
    next_case: usize,
    next_example: usize,
}

impl ExpandedCases {
    fn new() -> Self {
        Self {
            case_items: Vec::new(),
            module_tree: ModuleNode::new(Span::call_site()),
            leaf_names: BTreeMap::new(),
            next_case: 0,
            next_example: 0,
        }
    }

    fn allocate_example_const(&mut self, span: Span) -> Ident {
        let index = self.next_example;
        self.next_example += 1;
        format_ident!("__GWT_EXAMPLE_{index}", span = span)
    }

    fn emit_example_const(&mut self, constant: &Ident, value_type: &syn::Type, value: &syn::Expr) {
        self.case_items.push(quote! {
            #[cfg(test)]
            const #constant: #value_type = #value;
        });
    }

    fn register_case_test(&mut self, registration: CaseRegistration<'_>) -> TokenStream {
        let index = self.next_case;
        self.next_case += 1;
        let case_fn = format_ident!("__gwt_case_{index}", span = Span::mixed_site());
        self.case_items.push(expand_case_fn(
            registration.library,
            &case_fn,
            &registration.case,
            registration.execution,
            &registration.body,
        ));
        self.leaf_names
            .entry(registration.leaf_name.to_owned())
            .or_insert(registration.leaf_span);
        let mut node = &mut self.module_tree;
        for &segment in registration.module_segments {
            node = node
                .modules
                .entry(segment.to_owned())
                .or_insert_with(|| ModuleNode::new(registration.module_span));
        }
        node.tests.push(TestLeaf {
            name: registration.leaf_name.to_owned(),
            span: registration.leaf_span,
            case_fn,
            ignore: registration.ignore,
        });
        catalog_test_name(
            registration.library,
            registration.module_segments,
            registration.module_span,
            registration.leaf_name,
            registration.leaf_span,
        )
    }
}

struct CaseRegistration<'case> {
    library: &'case TokenStream,
    module_segments: &'case [&'case str],
    module_span: Span,
    leaf_name: &'case str,
    leaf_span: Span,
    case: TokenStream,
    ignore: TokenStream,
    execution: &'case ScenarioExecution,
    body: TokenStream,
}

struct ModuleNode {
    span: Span,
    modules: BTreeMap<String, Self>,
    tests: Vec<TestLeaf>,
}

impl ModuleNode {
    fn new(span: Span) -> Self {
        Self {
            span,
            modules: BTreeMap::new(),
            tests: Vec::new(),
        }
    }
}

struct TestLeaf {
    name: String,
    span: Span,
    case_fn: Ident,
    ignore: TokenStream,
}

struct ExpandedSteps<'scenario> {
    sentences: &'scenario ScenarioSteps<StepDeclaration>,
    native_body: TokenStream,
    execution: &'scenario ScenarioExecution,
}

fn expand_scenario(
    library: &TokenStream,
    scenario: &ScenarioDeclaration,
    expanded: &mut ExpandedCases,
) -> TokenStream {
    let behavior = scenario.behavior.literal();
    let sentence = &scenario.sentence;
    let catalog_body = match &scenario.body {
        ScenarioBody::ToDo => quote!(#library::scenario_catalog::ScenarioBody::ToDo),
        ScenarioBody::Written(written) => {
            let steps = expand_catalog_steps(library, &written.steps, |sentence| {
                let literal = &sentence.literal;
                quote!(#literal.to_owned())
            });
            let run = match &written.run {
                ScenarioRun::Runs => quote!(#library::scenario_catalog::ScenarioRun::Runs),
                ScenarioRun::Skipped { reason } => quote!(
                    #library::scenario_catalog::ScenarioRun::Skipped { reason: #reason.to_owned() }
                ),
            };
            let catalog_cases = expand_cases(library, &scenario.behavior, written, expanded);
            quote!(#library::scenario_catalog::ScenarioBody::Written {
                steps: ::std::boxed::Box::new(#steps),
                run: #run,
                cases: #catalog_cases,
            })
        }
    };
    let tags = scenario.tags.iter().map(Tag::as_str);
    quote! {
        #library::scenario_catalog::CatalogScenario {
            behavior: #behavior.to_owned(),
            sentence: #sentence.to_owned(),
            tags: #library::scenario_catalog::catalog_tags(#behavior, &[#(#tags),*])?,
            body: #catalog_body,
        }
    }
}

/// The attribute a skipped scenario's native tests carry, so the test harness ignores them.
fn ignore_attribute(run: &ScenarioRun) -> TokenStream {
    match run {
        ScenarioRun::Runs => TokenStream::new(),
        ScenarioRun::Skipped { reason } => quote!(#[ignore = #reason]),
    }
}

fn expand_cases(
    library: &TokenStream,
    behavior_id: &BehaviorDeclaration,
    scenario: &WrittenScenario,
    expanded: &mut ExpandedCases,
) -> TokenStream {
    let behavior = behavior_id.literal();
    let ignore = ignore_attribute(&scenario.run);
    let steps = ExpandedSteps {
        sentences: &scenario.steps,
        native_body: expand_steps(library, &scenario.steps),
        execution: &scenario.execution,
    };
    match &scenario.examples {
        ScenarioExamples::Single => {
            let module_segments: Vec<&str> = behavior_id
                .parent_segments()
                .iter()
                .map(String::as_str)
                .collect();
            let native_test = expanded.register_case_test(CaseRegistration {
                library,
                module_segments: &module_segments,
                module_span: behavior_id.span(),
                leaf_name: behavior_id.leaf_segment(),
                leaf_span: behavior_id.span(),
                case: quote!(#library::scenario_run::ScenarioCase::Single { behavior: #behavior }),
                ignore,
                execution: steps.execution,
                body: steps.native_body,
            });
            quote!(#library::scenario_catalog::ScenarioCases::Single {
                native_test: #native_test,
            })
        }
        ScenarioExamples::Table(table) => expand_examples(
            library,
            behavior_id,
            &behavior,
            &ignore,
            &steps,
            table,
            expanded,
        ),
    }
}

struct ExampleExpansionContext<'scenario> {
    library: &'scenario TokenStream,
    module_segments: &'scenario [&'scenario str],
    module_span: Span,
    behavior: &'scenario LitStr,
    ignore: &'scenario TokenStream,
    steps: &'scenario ExpandedSteps<'scenario>,
    table: &'scenario ExampleTable,
}

fn expand_examples(
    library: &TokenStream,
    behavior_id: &BehaviorDeclaration,
    behavior: &LitStr,
    ignore: &TokenStream,
    steps: &ExpandedSteps<'_>,
    table: &ExampleTable,
    expanded: &mut ExpandedCases,
) -> TokenStream {
    let module_segments: Vec<&str> = behavior_id.all_segments().collect();
    let context = ExampleExpansionContext {
        library,
        module_segments: &module_segments,
        module_span: behavior_id.span(),
        behavior,
        ignore,
        steps,
        table,
    };
    let rows: Vec<_> = table
        .rows
        .iter()
        .map(|row| expand_example(&context, row, expanded))
        .collect();
    quote!(#library::scenario_catalog::ScenarioCases::Examples {
        rows: ::std::vec![#(#rows),*],
    })
}

fn expand_example(
    context: &ExampleExpansionContext<'_>,
    row: &ExampleDeclaration,
    expanded: &mut ExpandedCases,
) -> TokenStream {
    let library = context.library;
    let binding = &context.table.binding;
    let behavior = context.behavior;
    let key = &row.key;
    let constant = expanded.allocate_example_const(row.span);
    expanded.emit_example_const(&constant, &context.table.value_type, &row.value);
    let body = &context.steps.native_body;
    let catalog_name = expanded.register_case_test(CaseRegistration {
        library,
        module_segments: context.module_segments,
        module_span: context.module_span,
        leaf_name: key,
        leaf_span: row.span,
        case: quote!(#library::scenario_run::ScenarioCase::Example {
            behavior: #behavior,
            key: #key,
        }),
        ignore: context.ignore.clone(),
        execution: context.steps.execution,
        body: quote! {
            let #binding = &#constant;
            #body
        },
    });
    let sentences = expand_catalog_steps(library, context.steps.sentences, |sentence| {
        expand_step_sentence(sentence, &constant)
    });
    quote!(#library::scenario_catalog::encode_example(
        #behavior,
        #key,
        #catalog_name,
        &#constant,
        #sentences,
    )?)
}

fn expand_root_modules(library: &TokenStream, root: &ModuleNode) -> TokenStream {
    let modules = root
        .modules
        .iter()
        .map(|(name, node)| expand_module(library, name, node, 0));
    quote!(#(#modules)*)
}

fn expand_module(
    library: &TokenStream,
    name: &str,
    node: &ModuleNode,
    parent_depth: usize,
) -> TokenStream {
    let depth = parent_depth + 1;
    let cfg_test = module_cfg_test(parent_depth);
    let visibility = caller_visibility(parent_depth);
    let ident = raw_segment_ident(name, node.span);
    let module_path_const = module_path_declaration(&node.tests, depth);
    let caller = super_path(depth);
    let tests = node.tests.iter().map(|leaf| {
        let leaf_ident = raw_segment_ident(&leaf.name, leaf.span);
        let case_fn = &leaf.case_fn;
        let ignore = &leaf.ignore;
        quote! {
            #[test]
            #ignore
            fn #leaf_ident(
            ) -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
                #caller::#case_fn()
            }
        }
    });
    let children = node
        .modules
        .iter()
        .map(|(child_name, child)| expand_module(library, child_name, child, depth));
    quote! {
        #cfg_test
        #visibility mod #ident {
            #module_path_const
            #(#tests)*
            #(#children)*
        }
    }
}

fn module_cfg_test(parent_depth: usize) -> TokenStream {
    if parent_depth == 0 {
        return quote!(#[cfg(test)]);
    }
    TokenStream::new()
}

fn module_path_declaration(tests: &[TestLeaf], depth: usize) -> TokenStream {
    if tests.is_empty() {
        return TokenStream::new();
    }
    let visibility = caller_visibility(depth);
    quote!(#visibility const __GWT_MODULE_PATH: &str = ::core::module_path!();)
}

fn expand_leaf_name_probes(leaf_names: &BTreeMap<String, Span>) -> TokenStream {
    if leaf_names.is_empty() {
        return TokenStream::new();
    }
    let probes = leaf_names.iter().map(|(name, span)| {
        let ident = raw_segment_ident(name, *span);
        quote! {
            pub(super) mod #ident {
                pub(in super::super) const PATH: &str = ::core::module_path!();
            }
        }
    });
    quote! {
        #[cfg(test)]
        mod __gwt_leaf_names {
            #(#probes)*
        }
    }
}

fn caller_visibility(hops_to_caller: usize) -> TokenStream {
    match hops_to_caller {
        0 => TokenStream::new(),
        1 => quote!(pub(super)),
        hops => {
            let path = super_path(hops);
            quote!(pub(in #path))
        }
    }
}

fn super_path(hops: usize) -> TokenStream {
    let supers = std::iter::repeat_n(quote!(super), hops);
    quote!(#(#supers)::*)
}

fn raw_segment_ident(segment: &str, span: Span) -> Ident {
    Ident::new_raw(segment, span)
}

fn expand_catalog_steps(
    library: &TokenStream,
    steps: &ScenarioSteps<StepDeclaration>,
    sentence: impl Fn(&StepSentence) -> TokenStream,
) -> TokenStream {
    let given = expand_catalog_phase(library, &steps.given, &sentence);
    let when = expand_catalog_phase(library, &steps.when, &sentence);
    let then = expand_catalog_phase(library, &steps.then, &sentence);
    quote!(#library::scenario_catalog::ScenarioSteps {
        given: #given,
        when: #when,
        then: #then,
        later: ::std::vec::Vec::new(),
    })
}

fn expand_catalog_phase(
    library: &TokenStream,
    phase: &PhaseSteps<StepDeclaration>,
    sentence: &impl Fn(&StepSentence) -> TokenStream,
) -> TokenStream {
    let primary = sentence(&phase.primary.sentence);
    let additional = phase.additional.iter().map(|step| {
        let label = expand_step_label(library, step.label);
        let content = sentence(&step.content.sentence);
        quote!(#library::scenario_catalog::AdditionalStep {
            label: #label,
            content: #content,
        })
    });
    quote!(#library::scenario_catalog::PhaseSteps {
        primary: #primary,
        additional: ::std::vec![#(#additional),*],
    })
}

fn catalog_test_name(
    library: &TokenStream,
    module_segments: &[&str],
    module_span: Span,
    leaf_name: &str,
    leaf_span: Span,
) -> TokenStream {
    let module_path = module_segments
        .iter()
        .map(|segment| raw_segment_ident(segment, module_span));
    let leaf_ident = raw_segment_ident(leaf_name, leaf_span);
    quote!(#library::scenario_catalog::native_test_name(
        self::#(#module_path)::*::__GWT_MODULE_PATH,
        self::__gwt_leaf_names::#leaf_ident::PATH,
    ))
}

fn expand_case_fn(
    library: &TokenStream,
    case_fn: &Ident,
    case: &TokenStream,
    execution: &ScenarioExecution,
    body: &TokenStream,
) -> TokenStream {
    let body = match execution {
        ScenarioExecution::Synchronous => body.clone(),
        ScenarioExecution::Async { keyword } => {
            quote_spanned!(keyword.span()=> #library::__run_tokio_scenario!(async { #body });)
        }
    };
    let steps = step_tracker();
    quote! {
        #[cfg(test)]
        fn #case_fn() -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
            #library::scenario_run::run_scenario(
                #case,
                #library::scenario_run::ScenarioSource { file: ::core::file!() },
                |#steps| { #body },
            )
        }
    }
}

/// The closure parameter that marks where each step's statements begin.
fn step_tracker() -> Ident {
    Ident::new("steps", Span::mixed_site())
}

fn expand_steps(library: &TokenStream, steps: &ScenarioSteps<StepDeclaration>) -> TokenStream {
    let tracker = step_tracker();
    let then = Ident::new("then_steps", Span::mixed_site());
    let mut steps: Vec<_> = steps
        .ordered()
        .map(|step| {
            let (block, enter, check_binding) = match &step.content.body {
                StepBody::Action(block) => {
                    let recorded = expand_recorded_step(library, step.recorded);
                    let lines = step_lines(library, block);
                    (block, quote!(#tracker.enter(#recorded, #lines);), None)
                }
                StepBody::Check { binding, block } => {
                    let lines = step_lines(library, block);
                    let start = match step.recorded.position {
                        RecordedStepPosition::Primary => {
                            quote!(let #then = #tracker.enter_then(#lines);)
                        }
                        RecordedStepPosition::Additional { ordinal, label } => {
                            let ordinal = expand_step_ordinal(ordinal);
                            let label = expand_step_label(library, label);
                            quote!(#then.enter_additional(#ordinal, #label, #lines);)
                        }
                    };
                    let enter = quote! {
                        #start
                        let #binding = #then.check();
                        let _ = #binding;
                    };
                    (block, enter, Some(binding.clone()))
                }
            };
            ExpandedStep {
                enter,
                check_binding,
                block: block.clone(),
            }
        })
        .collect();
    check_matcher_spellings(library, &mut steps);
    let steps = steps.iter().map(|step| {
        let enter = &step.enter;
        let statements = step.block.stmts.iter().map(expand_statement);
        quote! {
            #enter
            #(#statements)*
        }
    });
    quote!(#(#steps)*)
}

fn expand_step_ordinal(ordinal: NonZeroUsize) -> TokenStream {
    let index = ordinal.get() - 1;
    quote!(::core::num::NonZeroUsize::MIN.saturating_add(#index))
}

fn expand_step_label(library: &TokenStream, label: AdditionalStepLabel) -> TokenStream {
    let variant = match label {
        AdditionalStepLabel::And => quote!(And),
        AdditionalStepLabel::But => quote!(But),
    };
    quote!(#library::scenario_catalog::AdditionalStepLabel::#variant)
}

fn expand_recorded_step(library: &TokenStream, recorded: RecordedStep) -> TokenStream {
    let phase = match recorded.phase {
        StepPhase::Given => quote!(Given),
        StepPhase::When => quote!(When),
        StepPhase::Then => quote!(Then),
    };
    let phase = quote!(#library::scenario_run::StepPhase::#phase);
    match recorded.position {
        RecordedStepPosition::Primary => {
            quote!(#library::scenario_run::RecordedStep::primary(#phase))
        }
        RecordedStepPosition::Additional { ordinal, label } => {
            let ordinal = expand_step_ordinal(ordinal);
            let label = expand_step_label(library, label);
            quote!(#library::scenario_run::RecordedStep {
                phase: #phase,
                occurrence: #library::scenario_run::PhaseOccurrence::FIRST,
                position: #library::scenario_run::RecordedStepPosition::Additional {
                    ordinal: #ordinal,
                    label: #label,
                },
            })
        }
    }
}

fn step_lines(library: &TokenStream, block: &Block) -> TokenStream {
    let first = quote_spanned!(block.brace_token.span.open()=> ::core::line!());
    let last = quote_spanned!(block.brace_token.span.close()=> ::core::line!());
    quote!(#library::scenario_run::StepLines { first: #first, last: #last })
}

fn expand_statement(statement: &Stmt) -> TokenStream {
    match statement {
        Stmt::Expr(_, None) => quote!(#statement;),
        Stmt::Expr(_, Some(_)) | Stmt::Item(_) | Stmt::Local(_) | Stmt::Macro(_) => {
            quote!(#statement)
        }
    }
}
