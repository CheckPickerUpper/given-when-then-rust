use std::collections::HashMap;
use std::{mem, ptr};

use proc_macro2::{Ident, Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::visit_mut::{self, VisitMut};
use syn::{Block, Expr, ExprBinary, ExprMethodCall, UnOp, parse_quote};

use crate::assertion_bindings::Configured;
use crate::assertion_cfg::{all_conditions, any_configuration};
use crate::matcher_spelling::{MethodOperands, PredicateProbe, unparenthesized};

pub(crate) struct PredicateTypeChecks {
    pub(crate) operands: PredicateProbe,
    pub(crate) checks: Vec<CheckAdvice>,
}

pub(crate) struct CheckAdvice {
    pub(crate) message: String,
    pub(crate) check_span: Span,
    pub(crate) gates: Vec<TokenStream>,
}

struct PredicateExpansion {
    infer_operands: TokenStream,
    predicate: TokenStream,
    rules: &'static [&'static str],
}

fn expand_probe(
    library: &TokenStream,
    checks: &PredicateTypeChecks,
    expression: &Expr,
    uninhabited: &Ident,
) -> TokenStream {
    let scope = quote!(#library::matchers::predicate_spelling);
    let received_type = Ident::new("received_type", Span::mixed_site());
    let argument_type = Ident::new("argument_type", Span::mixed_site());
    let result = Ident::new("predicate_result", Span::mixed_site());
    let PredicateExpansion {
        infer_operands,
        predicate,
        rules,
    } = match (checks.operands, expression) {
        (PredicateProbe::Method(operands), Expr::MethodCall(method)) => method_probe(
            &scope,
            operands,
            method,
            uninhabited,
            &received_type,
            &argument_type,
        ),
        (PredicateProbe::IntegerOrdering, Expr::Binary(binary)) => {
            ordering_probe(&scope, binary, &received_type, &argument_type)
        }
        (PredicateProbe::Method(_) | PredicateProbe::IntegerOrdering, other) => {
            return syn::Error::new_spanned(other, "could not expand the matcher operand check")
                .into_compile_error();
        }
    };
    let advice = checks
        .checks
        .iter()
        .map(|check| expand_check_advice(&scope, check, rules, &received_type, &argument_type));
    let probe = quote! {
        {
            use #scope::PredicateSpelling as _;
            #infer_operands
            let #result: bool = #predicate;
            #(#advice)*
            #result
        }
    };
    let Some(active) = any_configuration(checks.checks.iter().map(|check| check.gates.as_slice()))
    else {
        return probe;
    };
    quote! {
        #[cfg(#active)]
        let #result = #probe;
        #[cfg(not(#active))]
        let #result = #scope::infer_operand(&#uninhabited);
        #result
    }
}

fn method_probe(
    scope: &TokenStream,
    operands: MethodOperands,
    method: &ExprMethodCall,
    uninhabited: &Ident,
    received_type: &Ident,
    argument_type: &Ident,
) -> PredicateExpansion {
    let received = &method.receiver;
    let receiver_declaration;
    let typed_receiver;
    if is_place_expression(received) {
        receiver_declaration = quote! {
            use #scope::PredicateReceiver as _;
            let #received_type = #scope::operand_type(&(#received));
        };
        typed_receiver = quote!((&#received_type).__gwt_predicate_receiver(&#uninhabited));
    } else {
        receiver_declaration = quote!(let mut #received_type = ::core::marker::PhantomData;);
        typed_receiver = quote!(#scope::remember_operand(&mut #received_type, #received));
    }
    let (rules, argument_declaration, typed_argument) = match operands {
        MethodOperands::Receiver(rules) => (
            rules,
            quote!(let #argument_type = #scope::operand_type(&());),
            TokenStream::new(),
        ),
        MethodOperands::Argument(rules) => {
            let argument = method.args.first();
            (
                rules,
                quote!(let mut #argument_type = ::core::marker::PhantomData;),
                quote!(#scope::remember_operand(&mut #argument_type, #argument)),
            )
        }
    };
    let predicate = &method.method;
    let turbofish = &method.turbofish;
    PredicateExpansion {
        infer_operands: quote!(#receiver_declaration #argument_declaration),
        predicate: quote!((#typed_receiver).#predicate #turbofish (#typed_argument)),
        rules,
    }
}

fn ordering_probe(
    scope: &TokenStream,
    binary: &ExprBinary,
    received_type: &Ident,
    argument_type: &Ident,
) -> PredicateExpansion {
    let left = &binary.left;
    let right = &binary.right;
    let operator = &binary.op;
    PredicateExpansion {
        infer_operands: quote! {
            let mut #received_type = ::core::marker::PhantomData;
            let mut #argument_type = ::core::marker::PhantomData;
        },
        // Comparison operators borrow their operands. Keep both as places so
        // type checking the extra arm cannot move an authored value.
        predicate: quote! {
            *#scope::remember_operand(&mut #received_type, &(#left))
                #operator *#scope::remember_operand(&mut #argument_type, &(#right))
        },
        rules: &["IntegerOrdering"],
    }
}

fn expand_check_advice(
    scope: &TokenStream,
    check: &CheckAdvice,
    rules: &[&str],
    received_type: &Ident,
    argument_type: &Ident,
) -> TokenStream {
    let message = &check.message;
    let span = check.check_span;
    let accept = Ident::new("accept_predicate", Span::mixed_site().located_at(span));
    let admitted = rules.iter().map(|_| quote!(()));
    let probes = rules.iter().map(|rule| {
        let rule = Ident::new(rule, Span::mixed_site());
        quote_spanned!(span=>
            (&#scope::predicate_operands::<#scope::#rule, _, _>(#received_type, #argument_type))
                .__gwt_matcher_spelling()
        )
    });
    let accept_at_check = quote_spanned!(span=> #accept((#(#probes,)*)););
    let active = all_conditions(&check.gates);
    quote! {
        #[cfg(#active)]
        {
            #[diagnostic::on_unimplemented(message = #message)]
            trait PredicateSpellingAccepted {}
            impl PredicateSpellingAccepted for (#(#admitted,)*) {}
            fn #accept(_: impl PredicateSpellingAccepted) {}
            #accept_at_check
        }
    }
}

fn is_place_expression(expression: &Expr) -> bool {
    let expression = unparenthesized(expression);
    matches!(expression, Expr::Path(_) | Expr::Field(_) | Expr::Index(_))
        || matches!(expression, Expr::Unary(expression) if matches!(expression.op, UnOp::Deref(_)))
}

pub(crate) fn rewrite_matcher_checks<'scenario>(
    library: &TokenStream,
    type_checks: HashMap<*const Expr, PredicateTypeChecks>,
    syntax_refusals: HashMap<*const Expr, Vec<Configured<syn::Error>>>,
    steps: impl IntoIterator<Item = &'scenario mut Block>,
) {
    let mut rewrite = PredicateRewrites {
        library,
        type_checks,
        syntax_refusals,
    };
    for step in steps {
        rewrite.visit_block_mut(step);
    }
}

struct PredicateRewrites<'library> {
    library: &'library TokenStream,
    type_checks: HashMap<*const Expr, PredicateTypeChecks>,
    syntax_refusals: HashMap<*const Expr, Vec<Configured<syn::Error>>>,
}

impl VisitMut for PredicateRewrites<'_> {
    fn visit_expr_mut(&mut self, expression: &mut Expr) {
        let key = ptr::from_ref(&*expression);
        visit_mut::visit_expr_mut(self, expression);
        if let Some(refusals) = self.syntax_refusals.remove(&key)
            && let Expr::MethodCall(method) = expression
        {
            let attributes = mem::take(&mut method.attrs);
            let guarded = refusals.into_iter().map(|refusal| {
                let active = all_conditions(&refusal.gates);
                let refusal = refusal.value.into_compile_error();
                quote!(#[cfg(#active)] { #refusal })
            });
            *expression = parse_quote! { #(#attributes)* { #(#guarded)* #method } };
            return;
        }
        let Some(checks) = self.type_checks.remove(&key) else {
            return;
        };
        let uninhabited = Ident::new("uninhabited", Span::mixed_site());
        let probe = expand_probe(self.library, &checks, expression, &uninhabited);
        let original = &*expression;
        // Only the original predicate runs. The uninhabited arm lets Rust check
        // its operands where their types are known, even when a later step uses its value.
        *expression = parse_quote! {
            match ::core::option::Option::<::core::convert::Infallible>::None {
                ::core::option::Option::Some(#uninhabited) => {
                    let _ = &#uninhabited;
                    #probe
                }
                ::core::option::Option::None => #original,
            }
        };
    }
}
