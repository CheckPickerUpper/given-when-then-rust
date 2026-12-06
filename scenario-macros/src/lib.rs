//! Generates the native tests and catalog from one declaration.

use proc_macro::TokenStream;
use syn::parse_macro_input;

mod assertion_bindings;
mod assertion_cfg;
mod catalog_declaration;
mod catalog_expansion;
mod condition_outcomes;
mod matcher_check_expansion;
mod matcher_spelling;
mod step_matcher_checks;
mod step_sentence_expansion;

use catalog_declaration::CatalogDeclaration;
use catalog_expansion::{CATALOG_TEST, expand_catalog};

/// Expands the catalog declaration forwarded by the library macro.
#[proc_macro]
pub fn __expand_scenarios(input: TokenStream) -> TokenStream {
    let declaration = parse_macro_input!(input as CatalogDeclaration);
    expand_catalog(&declaration).into()
}

/// Expands to the name of the ignored catalog test that `scenarios!` generates,
/// so the library and `cargo given-when-then` read the name the macro writes.
#[proc_macro]
pub fn catalog_test_name(_input: TokenStream) -> TokenStream {
    proc_macro::TokenTree::Literal(proc_macro::Literal::string(CATALOG_TEST)).into()
}
