#[given_when_then::feature("Checkout")]
mod checkout {
    #[rule("Members receive a checkout discount")]
    mod member_discounts {
        use serde::Serialize;

        use super::member_discount;

        #[derive(Serialize)]
        struct DiscountCase {
            subtotal_cents: u32,
            expected_discount_cents: u32,
        }

        #[scenario(
            behavior = "checkout.member_discount",
            tags = ["payments"],
            "A member gets a discount at checkout"
        )]
        fn member_discount_applies(case: &DiscountCase) {
            examples! {
                standard_order => DiscountCase {
                    subtotal_cents: 10_000,
                    expected_discount_cents: 1_000,
                },
                large_order => DiscountCase {
                    subtotal_cents: 25_000,
                    expected_discount_cents: 2_500,
                },
            }
            given!(
                "A member adds items worth <subtotal_cents> cents to their cart",
                {
                    let subtotal = case.subtotal_cents;
                }
            );
            when!("The member checks out", {
                let discount = member_discount(subtotal);
            });
            then!(
                "The receipt shows a discount of <expected_discount_cents> cents",
                |check| {
                    check
                        .expect(discount)
                        .to_equal(case.expected_discount_cents);
                }
            );
        }
    }

    #[scenario(behavior = "checkout.empty_order", "An empty order has no discount")]
    fn empty_order() {
        given!("A member has an empty cart", {
            let subtotal = 0;
        });
        when!("The member checks out", {
            let discount = member_discount(subtotal);
        });
        then!("The receipt shows no discount", |check| {
            check.expect(discount).to_equal(0);
        });
    }

    #[scenario(
        behavior = "checkout.store_credit",
        "Store credit pays for part of an order"
    )]
    #[ignore = "Waiting on the store credit API"]
    fn store_credit() {
        given!("A member has store credit toward an order", {
            let subtotal = 4_000_u32;
            let credit = 1_500_u32;
        });
        when!("The member checks out", {
            let charged = subtotal.saturating_sub(credit);
        });
        then!("Store credit pays for part of the order", |check| {
            check.expect(charged).to_equal(2_500);
        });
    }

    #[scenario(behavior = "checkout.gift_card", todo, "A gift card pays for an order")]
    fn gift_card() {}

    fn member_discount(subtotal_cents: u32) -> u32 {
        subtotal_cents / 10
    }
}

#[test]
fn an_example_keeps_its_fields_in_the_order_they_are_declared() {
    let catalog =
        serde_json::to_value(checkout::scenario_catalog().expect("The checkout catalog builds"))
            .expect("The catalog is JSON");
    let values = catalog
        .pointer("/features/0/sections/0/scenarios/0/body/cases/rows/0/values")
        .and_then(serde_json::Value::as_object)
        .expect("The standard order has values");

    assert_eq!(
        values.keys().collect::<Vec<_>>(),
        ["subtotal_cents", "expected_discount_cents"]
    );
}

#[test]
fn catalog_lists_the_checkout_rule_and_scenario_in_declaration_order() {
    let catalog = checkout::scenario_catalog().expect("The checkout catalog builds");
    let actual = serde_json::to_value(catalog).expect("The catalog is JSON");

    assert_eq!(
        actual,
        serde_json::json!({
            "features": [{
                "name": "Checkout",
                "sections": [{
                    "kind": "rule",
                    "name": "Members receive a checkout discount",
                    "scenarios": [{
                        "behavior": "checkout.member_discount",
                        "sentence": "A member gets a discount at checkout",
                        "tags": ["payments"],
                        "body": {
                            "kind": "written",
                            "steps": {
                                "given": { "primary": "A member adds items worth <subtotal_cents> cents to their cart", "additional": [] },
                                "when": { "primary": "The member checks out", "additional": [] },
                                "then": { "primary": "The receipt shows a discount of <expected_discount_cents> cents", "additional": [] },
                            },
                            "run": {"kind": "runs"},
                            "cases": {
                                "kind": "examples",
                                "rows": [
                                    {"key": "standard_order", "native_test": "checkout::member_discounts::member_discount_applies::standard_order", "values": {
                                        "subtotal_cents": 10_000, "expected_discount_cents": 1_000
                                    }, "steps": {
                                        "given": { "primary": "A member adds items worth 10000 cents to their cart", "additional": [] },
                                        "when": { "primary": "The member checks out", "additional": [] },
                                        "then": { "primary": "The receipt shows a discount of 1000 cents", "additional": [] },
                                    }},
                                    {"key": "large_order", "native_test": "checkout::member_discounts::member_discount_applies::large_order", "values": {
                                        "subtotal_cents": 25_000, "expected_discount_cents": 2_500
                                    }, "steps": {
                                        "given": { "primary": "A member adds items worth 25000 cents to their cart", "additional": [] },
                                        "when": { "primary": "The member checks out", "additional": [] },
                                        "then": { "primary": "The receipt shows a discount of 2500 cents", "additional": [] },
                                    }},
                                ],
                            },
                        },
                    }],
                }, {
                    "kind": "scenario",
                    "scenario": {
                        "behavior": "checkout.empty_order",
                        "sentence": "An empty order has no discount",
                        "tags": [],
                        "body": {
                            "kind": "written",
                            "steps": {
                                "given": { "primary": "A member has an empty cart", "additional": [] },
                                "when": { "primary": "The member checks out", "additional": [] },
                                "then": { "primary": "The receipt shows no discount", "additional": [] },
                            },
                            "run": {"kind": "runs"},
                            "cases": {"kind": "single", "native_test": "checkout::empty_order"},
                        },
                    },
                }, {
                    "kind": "scenario",
                    "scenario": {
                        "behavior": "checkout.store_credit",
                        "sentence": "Store credit pays for part of an order",
                        "tags": [],
                        "body": {
                            "kind": "written",
                            "steps": {
                                "given": { "primary": "A member has store credit toward an order", "additional": [] },
                                "when": { "primary": "The member checks out", "additional": [] },
                                "then": { "primary": "Store credit pays for part of the order", "additional": [] },
                            },
                            "run": {"kind": "skipped", "reason": "Waiting on the store credit API"},
                            "cases": {"kind": "single", "native_test": "checkout::store_credit"},
                        },
                    },
                }, {
                    "kind": "scenario",
                    "scenario": {
                        "behavior": "checkout.gift_card",
                        "sentence": "A gift card pays for an order",
                        "tags": [],
                        "body": {"kind": "to_do"},
                    },
                }],
            }],
        })
    );
}
