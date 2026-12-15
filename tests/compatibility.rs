use ml_style_eval::style::{StyleCompiler, optimize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[test]
fn optimizer_compatibility_cases() {
    let fixtures: Value = serde_json::from_str(include_str!("compatibility/optimizer.json")).unwrap();
    let fixtures = fixtures.as_object().unwrap();
    assert!(!fixtures.is_empty());
    for (name, fixture) in fixtures {
        let reason = fixture["reason"].as_str().expect("Each case needs a reason");
        let before = fixture.get("before").expect("Missing input style");
        let expected = fixture.get("after").expect("Missing expected style");
        let mut optimized = before.clone();
        optimize(&mut optimized);
        assert_eq!(&optimized, expected, "{name} ({reason})");
        assert_eq!(optimize(&mut optimized), 0, "{name} is not idempotent");

        let compile = |def: &Value| {
            StyleCompiler::new(def)
                .compile()
                .into_iter()
                .map(|layer| (layer.id().to_owned(), layer.same_layout(), layer.same_ref()))
                .collect::<Vec<_>>()
        };
        let original = compile(before);
        assert_eq!(original, compile(&optimized), "{name} changed layer sharing");
        if let Some(expected) = fixture.get("expected_sharing") {
            let mut by_group = BTreeMap::<usize, Vec<&str>>::new();
            for (id, _, same_ref) in &original {
                by_group.entry(*same_ref).or_default().push(id);
            }
            let actual = json!(by_group.into_values().collect::<Vec<_>>());
            assert_eq!(&actual, expected, "{name} ({reason})");
        }
    }
}
