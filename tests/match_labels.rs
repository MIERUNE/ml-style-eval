use ml_style_vm::{EvalContext, Feature, Properties, Value, compile_expression};
use serde_json::{Value as Json, json};

#[test]
fn match_reports_the_first_invalid_branch() {
    for (expression, path, message) in [
        (json!(["match", ["get", "k"], [3, 1, 3, "s"], ["unknown"], 0]), "[2]", "Branch labels must be unique."),
        (json!(["match", ["get", "k"], ["x", "z"], 1, "x", ["unknown"], 0]), "[4]", "Branch labels must be unique."),
        (json!(["match", ["get", "k"], -0.0, 1, 0, 2, 0]), "[4]", "Branch labels must be unique."),
        (json!(["match", ["get", "k"], [3, "s", 3], 1, 0]), "[2]", "Expected number but found string instead."),
    ] {
        let errors = compile_expression(&expression, &Json::Null, None).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].path, path);
        assert_eq!(errors[0].message, message);
    }
}

#[test]
fn match_preserves_arm_mapping_after_sorting() {
    for strings in [false, true] {
        let label = |n: i64| if strings { json!(format!("x{n:04}")) } else { json!(n) };
        let labels: Vec<_> = (0..4096).rev().map(label).collect();
        let input = json!(["match", ["get", "k"], labels, "many", label(-1), "one", "other"]);
        let expr = compile_expression(&input, &Json::Null, None).unwrap();
        for (n, expected) in [(-1, "one"), (0, "many"), (1753, "many"), (4095, "many"), (4096, "other")] {
            let Value::Object(props) = Value::from_json(&json!({"k":label(n)})) else { unreachable!() };
            let f = Feature::new(Properties::Object(props));
            let ctx = EvalContext::default().with_feature(&f);
            assert_eq!(expr.evaluate(&ctx).as_str(), Some(expected));
        }
    }
}
