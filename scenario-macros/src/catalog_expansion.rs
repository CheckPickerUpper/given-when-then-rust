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
    let mut native_items = Vec::new();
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
                        let scenario = expand_scenario(library, scenario);
                        native_items.push(scenario.native_items);
                        let entry = scenario.catalog_entry;
                        quote!(#library::scenario_catalog::FeatureSection::Scenario { scenario: #entry })
                    }
                    ScenarioGroup::Rule(rule) => {
                        let name = &rule.name;
                        let entries: Vec<_> = rule
                            .scenarios
                            .iter()
                            .map(|scenario| {
                                let scenario = expand_scenario(library, scenario);
                                native_items.push(scenario.native_items);
                                scenario.catalog_entry
                            })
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
    quote! {
        #(#native_items)*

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

struct ScenarioExpansion {
    native_items: TokenStream,
    catalog_entry: TokenStream,
}

struct CasesExpansion {
    native_items: TokenStream,
    catalog_cases: TokenStream,
}

struct ExpandedSteps<'scenario> {
    sentences: &'scenario ScenarioSteps<StepDeclaration>,
    native_body: TokenStream,
    execution: &'scenario ScenarioExecution,
}

fn expand_scenario(library: &TokenStream, scenario: &ScenarioDeclaration) -> ScenarioExpansion {
    let behavior = scenario.behavior.literal();
    let sentence = &scenario.sentence;
    let (native_items, catalog_body) = match &scenario.body {
        ScenarioBody::ToDo => (
            TokenStream::new(),
            quote!(#library::scenario_catalog::ScenarioBody::ToDo),
        ),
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
            let cases = expand_cases(library, &scenario.behavior, written);
            let catalog_cases = cases.catalog_cases;
            (
                cases.native_items,
                quote!(#library::scenario_catalog::ScenarioBody::Written {
                    steps: ::std::boxed::Box::new(#steps),
                    run: #run,
                    cases: #catalog_cases,
                }),
            )
        }
    };
    let tags = scenario.tags.iter().map(Tag::as_str);
    let catalog_entry = quote! {
        #library::scenario_catalog::CatalogScenario {
            behavior: #behavior.to_owned(),
            sentence: #sentence.to_owned(),
            tags: #library::scenario_catalog::catalog_tags(#behavior, &[#(#tags),*])?,
            body: #catalog_body,
        }
    };
    ScenarioExpansion {
        native_items,
        catalog_entry,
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
) -> CasesExpansion {
    let test_name = behavior_id.test_name();
    let behavior = behavior_id.literal();
    let ignore = ignore_attribute(&scenario.run);
    let steps = ExpandedSteps {
        sentences: &scenario.steps,
        native_body: expand_steps(library, &scenario.steps),
        execution: &scenario.execution,
    };
    match &scenario.examples {
        ScenarioExamples::Single => {
            let test = format_ident!("{test_name}", span = behavior.span());
            let case = quote!(#library::scenario_run::ScenarioCase::Single { behavior: #behavior });
            let native_test = catalog_test_name(library, &test);
            CasesExpansion {
                native_items: expand_native_test(
                    library,
                    &test,
                    &case,
                    &ignore,
                    steps.execution,
                    &steps.native_body,
                ),
                catalog_cases: quote!(#library::scenario_catalog::ScenarioCases::Single {
                    native_test: #native_test,
                }),
            }
        }
        ScenarioExamples::Table(table) => {
            expand_examples(library, &behavior, &test_name, &ignore, &steps, table)
        }
    }
}

fn expand_examples(
    library: &TokenStream,
    behavior: &LitStr,
    test_name: &str,
    ignore: &TokenStream,
    steps: &ExpandedSteps<'_>,
    table: &ExampleTable,
) -> CasesExpansion {
    let examples: Vec<_> = table
        .rows
        .iter()
        .map(|row| expand_example(library, behavior, test_name, ignore, steps, table, row))
        .collect();
    let native_items = examples.iter().map(|example| &example.native_items);
    let rows = examples.iter().map(|example| &example.catalog_entry);
    CasesExpansion {
        native_items: quote!(#(#native_items)*),
        catalog_cases: quote!(#library::scenario_catalog::ScenarioCases::Examples {
            rows: ::std::vec![#(#rows),*],
        }),
    }
}

fn expand_example(
    library: &TokenStream,
    behavior: &LitStr,
    test_name: &str,
    ignore: &TokenStream,
    steps: &ExpandedSteps<'_>,
    table: &ExampleTable,
    row: &ExampleDeclaration,
) -> ScenarioExpansion {
    let binding = &table.binding;
    let value_type = &table.value_type;
    let key = row.key.to_string();
    let value = &row.value;
    let test = format_ident!("{test_name}_example_{key}", span = row.key.span());
    let constant = format_ident!(
        "{}",
        test.to_string().to_ascii_uppercase(),
        span = row.key.span()
    );
    let case = quote!(#library::scenario_run::ScenarioCase::Example {
        behavior: #behavior,
        key: #key,
    });
    let body = &steps.native_body;
    let example_body = quote! {
        let #binding = &#constant;
        #body
    };
    let native_test = expand_native_test(
        library,
        &test,
        &case,
        ignore,
        steps.execution,
        &example_body,
    );
    let catalog_name = catalog_test_name(library, &test);
    let sentences = expand_catalog_steps(library, steps.sentences, |sentence| {
        expand_step_sentence(sentence, &constant)
    });
    ScenarioExpansion {
        native_items: quote! {
            #[cfg(test)]
            const #constant: #value_type = #value;
            #native_test
        },
        catalog_entry: quote!(#library::scenario_catalog::encode_example(
            #behavior,
            #key,
            #catalog_name,
            &#constant,
            #sentences,
        )?),
    }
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

fn catalog_test_name(library: &TokenStream, test: &Ident) -> TokenStream {
    quote!(#library::scenario_catalog::native_test_name(::std::concat!(::std::module_path!(), "::", ::std::stringify!(#test))))
}

fn expand_native_test(
    library: &TokenStream,
    test: &Ident,
    case: &TokenStream,
    ignore: &TokenStream,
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
        #[test]
        #ignore
        fn #test() -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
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
