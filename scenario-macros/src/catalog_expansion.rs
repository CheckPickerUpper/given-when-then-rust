use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use given_when_then_names::Tag;
use given_when_then_names::steps::{
    AdditionalStepLabel, PhaseSteps, RecordedStep, RecordedStepPosition, ScenarioSteps, StepPhase,
};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Attribute, Block, LitStr, Stmt};

use crate::assertion_cfg::{any_configuration, cfg_condition};
use crate::catalog_declaration::{
    FeatureDeclaration, FeatureMember, ModuleHeader, RuleDeclaration, RuleMember,
};
use crate::scenario_declaration::{
    BehaviorDeclaration, ExampleDeclaration, ExampleTable, ScenarioBody, ScenarioDeclaration,
    ScenarioExamples, ScenarioExecution, ScenarioRun, StepBody, StepDeclaration, WrittenScenario,
};
use crate::step_matcher_checks::{ExpandedStep, check_matcher_spellings};
use crate::step_sentence_expansion::{StepSentence, expand_step_sentence};

/// The name of the ignored test that saves a module's catalog.
pub(crate) const CATALOG_TEST: &str = "given_when_then_catalog";

/// The name of the catalog helper emitted inside each `#[rule]` module.
const RULE_CATALOG_FN: &str = "__gwt_rule_catalog";

pub(crate) fn expand_feature(declaration: &FeatureDeclaration) -> TokenStream {
    let library = &declaration.library;
    let catalog_test = Ident::new(CATALOG_TEST, Span::mixed_site());
    let rule_catalog_fn = Ident::new(RULE_CATALOG_FN, Span::mixed_site());
    let feature_name = &declaration.name;

    let mut module_items = Vec::new();
    let mut matchers = Vec::new();
    let mut sections = Vec::new();
    let mut leaf_probes = LeafNameProbes::new();
    let mut scenario_index: usize = 0;

    for member in &declaration.members {
        match member {
            FeatureMember::Item(item) => {
                module_items.push(quote!(#item));
            }
            FeatureMember::Matcher {
                cfg_attributes,
                matcher_type,
            } => {
                let position = quote_spanned!(matcher_type.span()=> #library::panic_location::SourcePosition {
                    file: ::std::convert::From::from(::core::file!()),
                    line: ::core::line!(),
                    column: ::core::column!(),
                });
                matchers.push((
                    cfg_attributes.clone(),
                    quote!(#library::scenario_catalog::register_matcher::<#matcher_type>(#position)),
                ));
            }
            FeatureMember::Scenario(scenario) => {
                let expanded = expand_scenario(library, scenario, scenario_index, &mut leaf_probes);
                scenario_index += 1;
                module_items.push(expanded.native_items);
                let entry = expanded.catalog_entry;
                sections.push((
                    scenario.cfg_attributes.clone(),
                    quote!(#library::scenario_catalog::FeatureSection::Scenario { scenario: #entry }),
                ));
            }
            FeatureMember::Rule(rule) => {
                let rule_ident = &rule.header.ident;
                let rule_name = &rule.name;
                module_items.push(expand_rule(library, rule, &rule_catalog_fn));
                sections.push((
                    rule.cfg_attributes.clone(),
                    quote!(#library::scenario_catalog::FeatureSection::Rule {
                        name: #rule_name.to_owned(),
                        scenarios: #rule_ident::#rule_catalog_fn()?,
                    }),
                ));
            }
        }
    }

    let sections_vec = expand_configured_vec(&sections);
    let matchers_vec = expand_configured_vec(&matchers);
    let leaf_name_probes = leaf_probes.expand();

    expand_module(
        &declaration.header,
        &quote! {
            #(#module_items)*
            #leaf_name_probes

            #[cfg(test)]
            pub(super) fn scenario_catalog(
            ) -> ::std::result::Result<#library::scenario_catalog::ScenarioCatalog, #library::CatalogRefusal> {
                ::std::result::Result::Ok(#library::scenario_catalog::ScenarioCatalog {
                    features: ::std::vec![#library::scenario_catalog::Feature {
                        name: #feature_name.to_owned(),
                        sections: #sections_vec,
                    }],
                    matchers: #matchers_vec,
                })
            }

            #[test]
            #[ignore = "cargo given-when-then runs this test to read the scenario catalog"]
            fn #catalog_test(
            ) -> ::std::result::Result<(), #library::scenario_catalog::CatalogRecordRefusal> {
                #library::scenario_catalog::record_catalog(::std::module_path!(), scenario_catalog())
            }
        },
    )
}

fn expand_rule(
    library: &TokenStream,
    rule: &RuleDeclaration,
    rule_catalog_fn: &Ident,
) -> TokenStream {
    let mut module_items = Vec::new();
    let mut scenarios = Vec::new();
    let mut leaf_probes = LeafNameProbes::new();
    let mut scenario_index: usize = 0;
    for member in &rule.members {
        match member {
            RuleMember::Item(item) => {
                module_items.push(quote!(#item));
            }
            RuleMember::Scenario(scenario) => {
                let expanded = expand_scenario(library, scenario, scenario_index, &mut leaf_probes);
                scenario_index += 1;
                module_items.push(expanded.native_items);
                scenarios.push((scenario.cfg_attributes.clone(), expanded.catalog_entry));
            }
        }
    }

    let scenarios_vec = expand_configured_vec(&scenarios);
    let leaf_name_probes = leaf_probes.expand();

    expand_module(
        &rule.header,
        &quote! {
            #(#module_items)*
            #leaf_name_probes

            #[cfg(test)]
            pub(super) fn #rule_catalog_fn(
            ) -> ::std::result::Result<::std::vec::Vec<#library::scenario_catalog::CatalogScenario>, #library::CatalogRefusal> {
                ::std::result::Result::Ok(#scenarios_vec)
            }
        },
    )
}

fn expand_module(header: &ModuleHeader, body: &TokenStream) -> TokenStream {
    let outer_attributes = &header.outer_attributes;
    let inner_attributes = &header.inner_attributes;
    let visibility = &header.visibility;
    let unsafety = &header.unsafety;
    let mod_token = &header.mod_token;
    let ident = &header.ident;

    quote! {
        #(#outer_attributes)*
        #visibility #unsafety #mod_token #ident {
            #(#inner_attributes)*
            #body
        }
    }
}

struct LeafNameProbes {
    entries: BTreeMap<String, LeafProbe>,
}

struct LeafProbe {
    span: Span,
    gates: Vec<Vec<TokenStream>>,
}

impl LeafNameProbes {
    fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    fn record(&mut self, name: &str, span: Span, cfg_attributes: &[Attribute]) -> Ident {
        let conditions: Vec<TokenStream> = cfg_attributes
            .iter()
            .filter_map(|attribute| cfg_condition(&attribute.meta))
            .collect();
        self.entries
            .entry(name.to_owned())
            .or_insert_with(|| LeafProbe {
                span,
                gates: Vec::new(),
            })
            .gates
            .push(conditions);
        Ident::new_raw(name, span)
    }

    fn expand(&self) -> TokenStream {
        if self.entries.is_empty() {
            return TokenStream::new();
        }
        let leaf_names_mod = leaf_names_module_ident();
        let path_const = leaf_path_const_ident();
        let probes = self.entries.iter().map(|(name, probe)| {
            let ident = Ident::new_raw(name, probe.span);
            let gate = any_configuration(probe.gates.iter().map(Vec::as_slice))
                .map(|condition| quote!(#[cfg(#condition)]));
            quote! {
                #gate
                pub(super) mod #ident {
                    pub(in super::super) const #path_const: &str = ::core::module_path!();
                }
            }
        });
        quote! {
            #[cfg(test)]
            mod #leaf_names_mod {
                #(#probes)*
            }
        }
    }
}

fn leaf_names_module_ident() -> Ident {
    Ident::new("__gwt_leaf_names", Span::mixed_site())
}

fn leaf_path_const_ident() -> Ident {
    Ident::new("PATH", Span::mixed_site())
}

fn module_path_const_ident() -> Ident {
    Ident::new("__GWT_MODULE_PATH", Span::mixed_site())
}

fn expand_configured_vec(entries: &[(Vec<Attribute>, TokenStream)]) -> TokenStream {
    let has_cfg = entries.iter().any(|(attributes, _)| !attributes.is_empty());
    if has_cfg {
        let items = entries.iter().map(|(attributes, expression)| {
            quote! {
                #(#attributes)*
                #expression
            }
        });
        return quote!(::std::vec::Vec::from([#(#items),*]));
    }
    let items = entries.iter().map(|(_, expression)| expression);
    quote!(::std::vec![#(#items),*])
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

fn expand_scenario(
    library: &TokenStream,
    scenario: &ScenarioDeclaration,
    scenario_index: usize,
    leaf_probes: &mut LeafNameProbes,
) -> ScenarioExpansion {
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
            let cases = expand_cases(
                library,
                &scenario.behavior,
                &scenario.cfg_attributes,
                written,
                scenario_index,
                leaf_probes,
            );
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
    cfg_attributes: &[Attribute],
    scenario: &WrittenScenario,
    scenario_index: usize,
    leaf_probes: &mut LeafNameProbes,
) -> CasesExpansion {
    let behavior = behavior_id.literal();
    let ignore = ignore_attribute(&scenario.run);
    let steps = ExpandedSteps {
        sentences: &scenario.steps,
        native_body: expand_steps(library, &scenario.steps),
        execution: &scenario.execution,
    };
    match &scenario.examples {
        ScenarioExamples::Single => {
            let fn_name = &scenario.fn_name;
            let leaf_ident =
                leaf_probes.record(&fn_name.unraw().to_string(), fn_name.span(), cfg_attributes);
            let leaf_names_mod = leaf_names_module_ident();
            let path_const = leaf_path_const_ident();
            let case = quote!(#library::scenario_run::ScenarioCase::Single { behavior: #behavior });
            let native_test = quote!(
                #library::scenario_catalog::native_test_name(
                    ::core::module_path!(),
                    #leaf_names_mod::#leaf_ident::#path_const,
                )
            );
            let body = wrap_execution_body(library, steps.execution, &steps.native_body);
            let tracker = step_tracker();
            let prelude_items = &scenario.prelude_items;
            let test_attributes = &scenario.test_attributes;
            CasesExpansion {
                native_items: quote! {
                    #(#cfg_attributes)*
                    #[test]
                    #(#test_attributes)*
                    #ignore
                    fn #fn_name() -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
                        #(#prelude_items)*
                        #library::scenario_run::run_scenario(
                            #case,
                            #library::scenario_run::ScenarioSource { file: ::core::file!() },
                            |#tracker| { #body },
                        )
                    }
                },
                catalog_cases: quote!(#library::scenario_catalog::ScenarioCases::Single {
                    native_test: #native_test,
                }),
            }
        }
        ScenarioExamples::Table(table) => expand_examples(
            &ExamplesExpansionInput {
                library,
                behavior: &behavior,
                cfg_attributes,
                scenario,
                scenario_index,
                steps: &steps,
                table,
            },
            leaf_probes,
        ),
    }
}

struct ExamplesExpansionInput<'scenario> {
    library: &'scenario TokenStream,
    behavior: &'scenario LitStr,
    cfg_attributes: &'scenario [Attribute],
    scenario: &'scenario WrittenScenario,
    scenario_index: usize,
    steps: &'scenario ExpandedSteps<'scenario>,
    table: &'scenario ExampleTable,
}

fn expand_examples(
    input: &ExamplesExpansionInput<'_>,
    leaf_probes: &mut LeafNameProbes,
) -> CasesExpansion {
    let library = input.library;
    let behavior = input.behavior;
    let cfg_attributes = input.cfg_attributes;
    let scenario = input.scenario;
    let scenario_index = input.scenario_index;
    let steps = input.steps;
    let table = input.table;
    let ignore = ignore_attribute(&scenario.run);
    let fn_name = &scenario.fn_name;
    let helper_ident = format_ident!("__gwt_run_{scenario_index}", span = Span::mixed_site());
    let module_path_const = module_path_const_ident();
    let case_key = Ident::new("case_key", Span::mixed_site());
    let binding = &table.binding;
    let value_type = &table.value_type;
    let prelude_items = &scenario.prelude_items;
    let body = wrap_execution_body(library, steps.execution, &steps.native_body);
    let tracker = step_tracker();

    let mut constants = Vec::new();
    let mut row_tests = Vec::new();
    let mut catalog_rows = Vec::new();

    let row_context = ExampleRowContext {
        library,
        behavior,
        cfg_attributes,
        test_attributes: &scenario.test_attributes,
        ignore: &ignore,
        fn_name,
        module_path_const: &module_path_const,
        scenario_index,
        helper_ident: &helper_ident,
        value_type,
        steps,
    };

    for (row_index, row) in table.rows.iter().enumerate() {
        let expanded = expand_example_row(&row_context, row_index, row, leaf_probes);
        constants.push(expanded.constant_item);
        row_tests.push(expanded.test_item);
        catalog_rows.push(expanded.catalog_entry);
    }

    CasesExpansion {
        native_items: quote! {
            #(#constants)*

            #(#cfg_attributes)*
            #[cfg(test)]
            fn #helper_ident(
                #case_key: &'static str,
                #binding: &#value_type,
            ) -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
                #(#prelude_items)*
                #library::scenario_run::run_scenario(
                    #library::scenario_run::ScenarioCase::Example {
                        behavior: #behavior,
                        key: #case_key,
                    },
                    #library::scenario_run::ScenarioSource { file: ::core::file!() },
                    |#tracker| { #body },
                )
            }

            #(#cfg_attributes)*
            #[cfg(test)]
            mod #fn_name {
                pub(super) const #module_path_const: &str = ::core::module_path!();
                #(#row_tests)*
            }
        },
        catalog_cases: quote!(#library::scenario_catalog::ScenarioCases::Examples {
            rows: ::std::vec![#(#catalog_rows),*],
        }),
    }
}

struct ExampleRowContext<'scenario> {
    library: &'scenario TokenStream,
    behavior: &'scenario LitStr,
    cfg_attributes: &'scenario [Attribute],
    test_attributes: &'scenario [Attribute],
    ignore: &'scenario TokenStream,
    fn_name: &'scenario Ident,
    module_path_const: &'scenario Ident,
    scenario_index: usize,
    helper_ident: &'scenario Ident,
    value_type: &'scenario syn::Type,
    steps: &'scenario ExpandedSteps<'scenario>,
}

struct ExpandedExampleRow {
    constant_item: TokenStream,
    test_item: TokenStream,
    catalog_entry: TokenStream,
}

fn expand_example_row(
    context: &ExampleRowContext<'_>,
    row_index: usize,
    row: &ExampleDeclaration,
    leaf_probes: &mut LeafNameProbes,
) -> ExpandedExampleRow {
    let library = context.library;
    let behavior = context.behavior;
    let cfg_attributes = context.cfg_attributes;
    let test_attributes = context.test_attributes;
    let ignore = context.ignore;
    let fn_name = context.fn_name;
    let module_path_const = context.module_path_const;
    let scenario_index = context.scenario_index;
    let helper_ident = context.helper_ident;
    let value_type = context.value_type;
    let key_ident = &row.key;
    let key_text = &row.key_name;
    let leaf_ident = leaf_probes.record(key_text, key_ident.span(), cfg_attributes);
    let leaf_names_mod = leaf_names_module_ident();
    let path_const = leaf_path_const_ident();
    let constant = format_ident!(
        "__GWT_EXAMPLE_{scenario_index}_{row_index}",
        span = Span::mixed_site()
    );
    let value = &row.value;
    let catalog_name = quote!(
        #library::scenario_catalog::native_test_name(
            #fn_name::#module_path_const,
            #leaf_names_mod::#leaf_ident::#path_const,
        )
    );
    let sentences = expand_catalog_steps(library, context.steps.sentences, |sentence| {
        expand_step_sentence(sentence, &constant)
    });
    ExpandedExampleRow {
        constant_item: quote! {
            #(#cfg_attributes)*
            #[cfg(test)]
            const #constant: #value_type = #value;
        },
        test_item: quote! {
            #[test]
            #(#test_attributes)*
            #ignore
            fn #key_ident() -> ::std::result::Result<(), #library::scenario_run::ScenarioRecordRefusal> {
                super::#helper_ident(#key_text, &super::#constant)
            }
        },
        catalog_entry: quote!(#library::scenario_catalog::encode_example(
            #behavior,
            #key_text,
            #catalog_name,
            &#constant,
            #sentences,
        )?),
    }
}

fn wrap_execution_body(
    library: &TokenStream,
    execution: &ScenarioExecution,
    body: &TokenStream,
) -> TokenStream {
    match execution {
        ScenarioExecution::Synchronous => body.clone(),
        ScenarioExecution::Async { keyword } => {
            quote_spanned!(keyword.span()=> #library::__run_tokio_scenario!(async { #body });)
        }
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
