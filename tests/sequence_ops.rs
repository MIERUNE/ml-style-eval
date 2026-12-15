use ml_style_eval::{EvalCtx, Feature, Properties, Value, create_expression};
use serde_json::{Value as Json, json};
use std::sync::Arc;

fn evaluate(expression: Json, props: Json) -> Result<Value, String> {
    let compiled = create_expression(&expression, &Json::Null, None).unwrap();
    let Value::Object(properties) = Value::from_json(&props) else { unreachable!() };
    let feature = Feature { properties: Properties::Object(properties), ..Feature::default() };
    let mut ctx = EvalCtx { feature: Some(&feature), ..EvalCtx::default() };
    compiled.evaluate_without_error_handling(&mut ctx).map_err(|err| err.message)
}

#[test]
fn index_of_accepts_utf16_offsets_and_returns_character_indices() {
    let find = |needle: &str, from: f64| {
        evaluate(json!(["index-of", needle, ["get", "label"], from]), json!({"label":"a🚉駅🚉b"}))
            .unwrap()
            .as_f64()
            .unwrap()
    };
    assert_eq!(find("🚉", -1.), 1.);
    assert_eq!(find("🚉", 1.9), 1.);
    assert_eq!(find("🚉", 2.), 3.);
    assert_eq!(find("駅", 3.), 2.);
    assert_eq!(find("駅", 4.), -1.);
    assert_eq!(find("", 2.), 2.);
    assert_eq!(find("", 999.), 5.);
    assert_eq!(
        evaluate(json!(["index-of", "🚉", ["get", "label"], 7]), json!({"label":"station🚉"})).unwrap().as_f64(),
        Some(7.),
    );
}

#[test]
fn slice_clamps_character_offsets_without_splitting_unicode() {
    for (label, start, end, expected) in [
        ("abc", -2., 8., "bc"),
        ("a🚉駅b", 1., -1., "🚉駅"),
        ("a🚉駅b", 3., 1., ""),
        ("🚉駅", -10., 1., "🚉"),
        ("🚉駅", 3., 7., ""),
        ("a🚉駅b", -2., 3., "駅"),
        ("🚉駅", -0.5, 1.9, "🚉"),
        ("🚉駅", -1e100, 1e100, "🚉駅"),
    ] {
        let value = evaluate(json!(["slice", ["get", "label"], start, end]), json!({"label":label})).unwrap();
        assert_eq!(value.as_str(), Some(expected));
    }
}

#[test]
fn whole_slices_reuse_feature_storage() {
    let Value::Object(properties) = Value::from_json(&json!({"text": "東京🚉", "items": [1, 2, 3]})) else {
        unreachable!()
    };
    let feature = Feature { properties: Properties::Object(properties), ..Feature::default() };
    let mut ctx = EvalCtx { feature: Some(&feature), ..EvalCtx::default() };
    for key in ["text", "items"] {
        let expression = create_expression(&json!(["slice", ["get", key], 0]), &Json::Null, None).unwrap();
        let result = expression.evaluate_without_error_handling(&mut ctx).unwrap();
        match (feature.properties.get(key).unwrap(), result) {
            (Value::String(source), Value::String(result)) => assert!(Arc::ptr_eq(source, &result)),
            (Value::Array(source), Value::Array(result)) => assert!(Arc::ptr_eq(source, &result)),
            _ => panic!("unexpected slice result"),
        }
    }
}

#[test]
fn coercions_stop_at_success_and_report_only_the_last_failure() {
    let color = json!(["to-color", ["get", "bad"], ["get", "next"], ["error", "should not run"]]);
    let value = evaluate(color, json!({"bad":[-1,2,3], "next":[255,0,0,0.5]})).unwrap();
    assert_eq!(value.to_js_string(), "rgba(255,0,0,0.5)");
    let fails = json!(["to-color", ["get", "bad"], ["get", "next"]]);
    assert_eq!(
        evaluate(fails, json!({"bad":[1], "next":[0,1,2,3]})).unwrap_err(),
        "Invalid rgba value [0, 1, 2, 3]: 'a' must be between 0 and 1."
    );
    let number = json!(["to-number", ["get", "x"], 10]);
    assert_eq!(evaluate(number, json!({"x":["4"]})).unwrap().as_f64(), Some(4.));
}
