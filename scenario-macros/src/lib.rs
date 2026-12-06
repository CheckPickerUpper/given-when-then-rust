//! Generates the native tests and catalog from one declaration.

use proc_macro::TokenStream;
use syn::{ItemMod, parse_macro_input};

mod assertion_bindings;
mod assertion_cfg;
mod catalog_declaration;
mod catalog_expansion;
mod condition_outcomes;
mod matcher_check_expansion;
mod matcher_spelling;
mod scenario_declaration;
mod step_matcher_checks;
mod step_sentence_expansion;

use catalog_declaration::{FeatureAttributes, parse_feature_declaration};
use catalog_expansion::{CATALOG_TEST, expand_feature};

/// Marks an inline `mod` as a feature containing `#[scenario]` functions and `#[rule]` modules.
#[proc_macro_attribute]
pub fn feature(attributes: TokenStream, item: TokenStream) -> TokenStream {
    let attributes = parse_macro_input!(attributes as FeatureAttributes);
    let module = parse_macro_input!(item as ItemMod);
    match parse_feature_declaration(attributes, module) {
        Ok(declaration) => expand_feature(&declaration).into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// Expands to the name of the ignored catalog test that `#[feature]` generates,
/// so the library and `cargo given-when-then` read the name the macro writes.
#[proc_macro]
pub fn catalog_test_name(_input: TokenStream) -> TokenStream {
    proc_macro::TokenTree::Literal(proc_macro::Literal::string(CATALOG_TEST)).into()
}
