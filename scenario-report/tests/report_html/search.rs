use super::{fixtures::*, *};

#[test]
fn search_reads_the_case_context_filled_steps_values_and_tags_in_rows_and_problems() {
    let mut row = example_row(
        "coupon_order",
        1300,
        ran_once(
            "coupon.json",
            example_case("coupon_order"),
            panicked_in_then(),
            Duration::from_millis(2),
            "1970-01-01T00:00:12Z",
        ),
        steps_of("A <gift> cart", "The member pays", "The coupon applies"),
    );
    row.values =
        json!({"eligible": true, "disabled": false, "unused": null, "caption": "Member \"Gold\""});
    let mut rule = member_discount_rule(vec![row]);
    let FeatureSection::Rule { scenarios, .. } = &mut rule else {
        panic!("The fixture is a rule");
    };
    scenarios.first_mut().expect("The rule has a scenario").tags = tags(&["payments"]);
    let html = render(&one_checkout_report(vec![rule, gift_card_to_do()]));
    let searches = attribute_values(&html, "data-search=\"");
    let expected = "Checkout Members receive a checkout discount A member gets a discount at checkout payments A &#60;gift&#62; cart The member pays The coupon applies coupon_order Eligible Yes · Disabled No · Unused None · Caption Member &#34;Gold&#34;";

    assert_eq!(searches.iter().filter(|&&text| text == expected).count(), 1);
    assert!(html.contains("<p class=\"example-values\">Eligible Yes · Disabled No · Unused None · Caption Member &#34;Gold&#34;</p>"));
    assert!(searches.contains(&"Checkout A gift card pays for an order"));
    assert!(html.contains("<label for=\"case-search\">Search cases</label>"));
    assert!(html.contains("<input id=\"case-search\" type=\"search\""));
}
