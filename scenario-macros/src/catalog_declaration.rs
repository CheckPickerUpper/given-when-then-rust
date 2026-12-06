use std::collections::BTreeMap;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{
    AttrStyle, Attribute, Error, Ident, Item, ItemMacro, ItemMod, LitStr, Path, Result, Token,
    Type, Visibility,
    parse::{Parse, ParseStream},
};

use crate::scenario_declaration::{
    ScenarioDeclaration, parse_scenario_declaration, record_behavior_id,
};

pub(crate) struct FeatureAttributes {
    pub(crate) name: LitStr,
    pub(crate) library: TokenStream,
}

pub(crate) struct ModuleHeader {
    pub(crate) outer_attributes: Vec<Attribute>,
    pub(crate) inner_attributes: Vec<Attribute>,
    pub(crate) visibility: Visibility,
    pub(crate) unsafety: Option<Token![unsafe]>,
    pub(crate) mod_token: Token![mod],
    pub(crate) ident: Ident,
}

pub(crate) struct FeatureDeclaration {
    pub(crate) name: LitStr,
    pub(crate) library: TokenStream,
    pub(crate) header: ModuleHeader,
    pub(crate) members: Vec<FeatureMember>,
}

pub(crate) enum FeatureMember {
    Item(Box<Item>),
    Matcher {
        cfg_attributes: Vec<Attribute>,
        matcher_type: Box<Type>,
    },
    Scenario(Box<ScenarioDeclaration>),
    Rule(Box<RuleDeclaration>),
}

pub(crate) struct RuleDeclaration {
    pub(crate) name: LitStr,
    pub(crate) header: ModuleHeader,
    pub(crate) cfg_attributes: Vec<Attribute>,
    pub(crate) members: Vec<RuleMember>,
}

pub(crate) enum RuleMember {
    Item(Box<Item>),
    Scenario(Box<ScenarioDeclaration>),
}

enum ItemRole {
    Normal,
    Rule(Attribute),
    Scenario(Attribute),
}

impl Parse for FeatureAttributes {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name: LitStr = input.parse()?;
        let mut library = quote!(::given_when_then);
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if !input.is_empty() {
                input.parse::<Token![crate]>()?;
                input.parse::<Token![=]>()?;
                let path: Path = input.parse()?;
                library = quote!(#path);
                if input.peek(Token![,]) {
                    input.parse::<Token![,]>()?;
                }
            }
        }
        if !input.is_empty() {
            return Err(input
                .error("Expected `#[feature(\"Name\")]` or `#[feature(\"Name\", crate = path)]`"));
        }
        Ok(Self { name, library })
    }
}

pub(crate) fn parse_feature_declaration(
    attributes: FeatureAttributes,
    module: ItemMod,
) -> Result<FeatureDeclaration> {
    let (header, items) = extract_module_header(module, "feature")?;
    let mut members = Vec::new();
    let mut behavior_ids = BTreeMap::new();
    for item in items {
        let member = parse_feature_member(item, &mut behavior_ids)?;
        members.push(member);
    }
    if behavior_ids.is_empty() {
        return Err(Error::new(
            header.ident.span(),
            "Declare at least one #[scenario] in a #[feature] module",
        ));
    }
    Ok(FeatureDeclaration {
        name: attributes.name,
        library: attributes.library,
        header,
        members,
    })
}

fn parse_feature_member(
    item: Item,
    behavior_ids: &mut BTreeMap<String, Span>,
) -> Result<FeatureMember> {
    match classify_item_role(&item)? {
        ItemRole::Rule(rule_attribute) => {
            let Item::Mod(rule_module) = item else {
                return Err(Error::new_spanned(
                    rule_attribute,
                    "Put #[rule] on an inline `mod name { ... }` block",
                ));
            };
            let rule = parse_rule_declaration(&rule_attribute, rule_module, behavior_ids)?;
            Ok(FeatureMember::Rule(Box::new(rule)))
        }
        ItemRole::Scenario(scenario_attribute) => {
            let scenario = parse_scenario_item(&scenario_attribute, item, behavior_ids)?;
            Ok(FeatureMember::Scenario(scenario))
        }
        ItemRole::Normal => {
            if let Item::Macro(item_macro) = &item
                && is_matcher_macro(item_macro)
            {
                let matcher_type: Type = syn::parse2(item_macro.mac.tokens.clone())?;
                let cfg_attributes = collect_cfg_attributes(&item_macro.attrs);
                return Ok(FeatureMember::Matcher {
                    cfg_attributes,
                    matcher_type: Box::new(matcher_type),
                });
            }
            Ok(FeatureMember::Item(Box::new(item)))
        }
    }
}

fn parse_rule_declaration(
    rule_attribute: &Attribute,
    mut rule_module: ItemMod,
    behavior_ids: &mut BTreeMap<String, Span>,
) -> Result<RuleDeclaration> {
    let name = rule_attribute.parse_args_with(parse_rule_name)?;
    rule_module
        .attrs
        .retain(|attribute| !is_outer_named_attribute(attribute, "rule"));
    let (header, items) = extract_module_header(rule_module, "rule")?;
    let cfg_attributes = collect_cfg_attributes(&header.outer_attributes);
    let mut members = Vec::new();
    let mut has_scenario = false;
    for item in items {
        match classify_item_role(&item)? {
            ItemRole::Rule(nested_rule) => {
                return Err(Error::new_spanned(
                    nested_rule,
                    "A #[rule] module cannot contain a nested #[rule]",
                ));
            }
            ItemRole::Scenario(scenario_attribute) => {
                let scenario = parse_scenario_item(&scenario_attribute, item, behavior_ids)?;
                has_scenario = true;
                members.push(RuleMember::Scenario(scenario));
            }
            ItemRole::Normal => {
                if let Item::Macro(item_macro) = &item
                    && is_matcher_macro(item_macro)
                {
                    return Err(Error::new_spanned(
                        item_macro,
                        "Declare matcher!(...) directly in the #[feature] module",
                    ));
                }
                members.push(RuleMember::Item(Box::new(item)));
            }
        }
    }
    if !has_scenario {
        return Err(Error::new(
            header.ident.span(),
            "Declare at least one #[scenario] in a #[rule] module",
        ));
    }
    Ok(RuleDeclaration {
        name,
        header,
        cfg_attributes,
        members,
    })
}

fn parse_scenario_item(
    scenario_attribute: &Attribute,
    item: Item,
    behavior_ids: &mut BTreeMap<String, Span>,
) -> Result<Box<ScenarioDeclaration>> {
    let Item::Fn(function) = item else {
        return Err(Error::new_spanned(
            scenario_attribute,
            "Put #[scenario] on a `fn` item",
        ));
    };
    let scenario = parse_scenario_declaration(scenario_attribute, function)?;
    record_behavior_id(behavior_ids, &scenario)?;
    Ok(Box::new(scenario))
}

fn extract_module_header(
    module: ItemMod,
    attribute_name: &str,
) -> Result<(ModuleHeader, Vec<Item>)> {
    let Some((_, items)) = module.content else {
        return Err(Error::new_spanned(
            &module,
            format!(
                "Put #[{attribute_name}] on an inline `mod name {{ ... }}` block, not an external `mod name;`"
            ),
        ));
    };
    let (outer_attributes, inner_attributes) = partition_module_attributes(module.attrs);
    let header = ModuleHeader {
        outer_attributes,
        inner_attributes,
        visibility: module.vis,
        unsafety: module.unsafety,
        mod_token: module.mod_token,
        ident: module.ident,
    };
    Ok((header, items))
}

fn parse_rule_name(input: ParseStream<'_>) -> Result<LitStr> {
    let name: LitStr = input.parse()?;
    if input.peek(Token![,]) {
        input.parse::<Token![,]>()?;
    }
    if !input.is_empty() {
        return Err(input.error("Expected `#[rule(\"Rule name\")]`"));
    }
    Ok(name)
}

fn classify_item_role(item: &Item) -> Result<ItemRole> {
    let mut rule: Option<Attribute> = None;
    let mut scenario: Option<Attribute> = None;
    for attribute in item_attributes(item) {
        if is_outer_named_attribute(attribute, "rule") {
            if rule.is_some() {
                return Err(Error::new_spanned(
                    attribute,
                    "Declare #[rule] at most once on a module",
                ));
            }
            rule = Some(attribute.clone());
        } else if is_outer_named_attribute(attribute, "scenario") {
            if scenario.is_some() {
                return Err(Error::new_spanned(
                    attribute,
                    "Declare #[scenario] at most once on a function",
                ));
            }
            scenario = Some(attribute.clone());
        }
    }
    match (rule, scenario) {
        (Some(_), Some(second)) => Err(Error::new_spanned(
            second,
            "An item cannot carry both #[rule] and #[scenario]",
        )),
        (Some(attribute), None) => Ok(ItemRole::Rule(attribute)),
        (None, Some(attribute)) => Ok(ItemRole::Scenario(attribute)),
        (None, None) => Ok(ItemRole::Normal),
    }
}

fn item_attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        Item::Verbatim(_) | _ => &[],
    }
}

fn is_matcher_macro(item_macro: &ItemMacro) -> bool {
    item_macro.ident.is_none() && item_macro.mac.path.is_ident("matcher")
}

pub(crate) fn is_outer_named_attribute(attribute: &Attribute, name: &str) -> bool {
    matches!(attribute.style, AttrStyle::Outer) && attribute.path().is_ident(name)
}

fn collect_cfg_attributes(attributes: &[Attribute]) -> Vec<Attribute> {
    attributes
        .iter()
        .filter(|attribute| is_outer_named_attribute(attribute, "cfg"))
        .cloned()
        .collect()
}

fn partition_module_attributes(attributes: Vec<Attribute>) -> (Vec<Attribute>, Vec<Attribute>) {
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    for attribute in attributes {
        match attribute.style {
            AttrStyle::Outer => outer.push(attribute),
            AttrStyle::Inner(_) => inner.push(attribute),
        }
    }
    (outer, inner)
}

#[cfg(test)]
mod tests {
    use syn::ItemMod;

    use crate::scenario_declaration::{ScenarioBody, ScenarioExecution};

    use super::{FeatureAttributes, FeatureDeclaration, FeatureMember, parse_feature_declaration};

    const STEPS: &str = r#"{
        given!("A member's cart", { let subtotal = 0; });
        when!("The member checks out", { let paid = subtotal; });
        then!("Store credit pays for part of the order", |check| { assert_eq!(paid, 0); });
    }"#;

    fn parse_feature(attributes: &str, module: &str) -> syn::Result<FeatureDeclaration> {
        let attributes: FeatureAttributes = syn::parse_str(attributes)?;
        let module: ItemMod = syn::parse_str(module)?;
        parse_feature_declaration(attributes, module)
    }

    fn feature_refusal(attributes: &str, module: &str) -> String {
        match parse_feature(attributes, module) {
            Ok(_) => panic!("The declaration is refused:\n{attributes}\n{module}"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn external_feature_module_is_refused() {
        assert_eq!(
            feature_refusal(r#""Checkout""#, "mod checkout;"),
            "Put #[feature] on an inline `mod name { ... }` block, not an external `mod name;`"
        );
    }

    #[test]
    fn empty_feature_module_is_refused() {
        assert_eq!(
            feature_refusal(r#""Checkout""#, "mod checkout { const X: u32 = 1; }"),
            "Declare at least one #[scenario] in a #[feature] module"
        );
    }

    #[test]
    fn empty_rule_module_is_refused() {
        assert_eq!(
            feature_refusal(
                r#""Checkout""#,
                r#"mod checkout {
                    #[rule("Discounts")]
                    mod discounts {
                        const RATE: u32 = 10;
                    }
                }"#
            ),
            "Declare at least one #[scenario] in a #[rule] module"
        );
    }

    #[test]
    fn nested_rule_module_is_refused() {
        assert_eq!(
            feature_refusal(
                r#""Checkout""#,
                &format!(
                    r#"mod checkout {{
                        #[rule("Outer")]
                        mod outer {{
                            #[rule("Inner")]
                            mod inner {{
                                #[scenario(behavior = "checkout.nested", "Nested")]
                                fn nested() {STEPS}
                            }}
                        }}
                    }}"#
                )
            ),
            "A #[rule] module cannot contain a nested #[rule]"
        );
    }

    #[test]
    fn duplicate_behavior_id_across_feature_and_rule_is_refused() {
        assert_eq!(
            feature_refusal(
                r#""Checkout""#,
                &format!(
                    r#"mod checkout {{
                        #[scenario(behavior = "checkout.dup", "First")]
                        fn first() {STEPS}
                        #[rule("Discounts")]
                        mod discounts {{
                            #[scenario(behavior = "checkout.dup", "Second")]
                            fn second() {STEPS}
                        }}
                    }}"#
                )
            ),
            "Duplicate behavior ID \"checkout.dup\""
        );
    }

    #[test]
    fn crate_path_override_is_parsed() {
        let feature = parse_feature(
            r#""Balances", crate = gwt"#,
            &format!(
                r#"mod balances {{
                    #[scenario(behavior = "balance.check", "Checks balance")]
                    async fn check_balance() {STEPS}
                }}"#
            ),
        )
        .unwrap_or_else(|error| panic!("Valid crate override is accepted: {error}"));
        assert_eq!(feature.library.to_string(), "gwt");
        let [FeatureMember::Scenario(scenario)]: [FeatureMember; 1] = feature
            .members
            .try_into()
            .unwrap_or_else(|_| panic!("Expected one scenario"))
        else {
            panic!("Expected a scenario");
        };
        let ScenarioBody::Written(written) = scenario.body else {
            panic!("Expected a written scenario");
        };
        assert!(matches!(written.execution, ScenarioExecution::Async { .. }));
    }
}
