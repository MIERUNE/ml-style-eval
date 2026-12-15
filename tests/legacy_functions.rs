use ml_style_eval::{
    EvalCtx, Feature, Properties, Value, compile_expression, convert_token_string, style::resolve_tokens,
};
use serde_json::{Value as Json, json};

fn feature(properties: Json) -> Feature {
    let Value::Object(map) = Value::from_json(&properties) else { unreachable!() };
    Feature::new(Properties::Object(map))
}

#[test]
fn expanded_templates_agree_with_direct_substitution() {
    let data = feature(json!({"name":"Tokyo","名称":"東京","n":4}));
    let ctx = EvalCtx::default().with_feature(&data);
    for text in ["{{名称}}", "x {}{name}{n} / {missing}", "{n}", "{name", "{a{n}b}"] {
        let expression = compile_expression(&convert_token_string(text), &json!({"type":"string"}), None).unwrap();
        let result = expression.try_evaluate(&ctx).unwrap();
        assert_eq!(result.as_str(), Some(resolve_tokens(&data.properties, text).as_str()), "{text}");
    }
}
