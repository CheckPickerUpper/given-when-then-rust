use given_when_then::scenario_catalog::CatalogExample;

#[test]
fn open_source_9l5m_catalog_keeps_example_integers_exact() {
    let authored = r#"{
        "key": "large_score",
        "native_test": "open_source_9l5m_exact_integer_test",
        "values": {"score": 18446744073709551617, "penalty": -9223372036854775809},
        "steps": {
            "given": {"primary": "The player has 18446744073709551617 points", "additional": []},
            "when": {"primary": "A penalty is applied", "additional": []},
            "then": {"primary": "The penalty is -9223372036854775809", "additional": []}
        }
    }"#;
    let row: CatalogExample = serde_json::from_str(authored).expect("The example catalog is valid");
    let values = serde_json::to_string(&row.values).expect("The example values can be saved");
    assert_eq!(
        values,
        r#"{"score":18446744073709551617,"penalty":-9223372036854775809}"#,
    );
}
