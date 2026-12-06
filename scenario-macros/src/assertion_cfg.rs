use proc_macro2::TokenStream;
use quote::quote;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Meta, Token};

pub(crate) fn cfg_condition(meta: &Meta) -> Option<TokenStream> {
    let Meta::List(attribute) = meta else {
        return None;
    };
    if attribute.path.is_ident("cfg") {
        return Some(attribute.tokens.clone());
    }
    if !attribute.path.is_ident("cfg_attr") {
        return None;
    }
    let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
    let Ok(entries) = parser.parse2(attribute.tokens.clone()) else {
        return None;
    };
    let mut entries = entries.iter();
    let trigger = entries.next()?;
    let conditions: Vec<_> = entries.filter_map(cfg_condition).collect();
    if conditions.is_empty() {
        return None;
    }
    Some(quote!(any(not(#trigger), all(#(#conditions),*))))
}

pub(crate) fn all_conditions(conditions: &[TokenStream]) -> TokenStream {
    quote!(all(#(#conditions),*))
}

pub(crate) fn any_configuration<'condition>(
    alternatives: impl IntoIterator<Item = &'condition [TokenStream]>,
) -> Option<TokenStream> {
    let mut configurations = Vec::new();
    for alternative in alternatives {
        if alternative.is_empty() {
            return None;
        }
        configurations.push(all_conditions(alternative));
    }
    Some(quote!(any(#(#configurations),*)))
}
