use ml_style_vm::{
    EvalContext, Feature, Properties, Value, compile_expression, convert_token_string, style::resolve_tokens,
};
use serde_json::{Value as Json, json};

fn feature(properties: Json) -> Feature {
    let Value::Object(map) = Value::from_json(&properties) else { unreachable!() };
    Feature::new(Properties::Object(map))
}

#[test]
fn expanded_templates_agree_with_direct_substitution() {
    let data = feature(json!({"name":"Tokyo","名称":"東京","n":4}));
    let ctx = EvalContext::default().with_feature(&data);
    for text in ["{{名称}}", "x {}{name}{n} / {missing}", "{n}", "{name", "{a{n}b}"] {
        let expression = compile_expression(&convert_token_string(text), &json!({"type":"string"}), None).unwrap();
        let result = expression.try_evaluate(&ctx).unwrap();
        assert_eq!(result.as_str(), Some(resolve_tokens(&data.properties, text).as_str()), "{text}");
    }
}

fn number_spec() -> Json {
    json!({"type":"number", "default":1, "property-type":"data-driven",
        "expression":{"interpolated":true, "parameters":["zoom","feature"]}})
}

#[test]
fn conflicting_stops_stay_on_the_direct_evaluator() {
    use ml_style_vm::{
        compile_property_expression, convert_function,
        style::{Style, migrate},
    };
    for (f, index, z, expected, converted) in [
        (json!({"stops":[[1,2],[1.0,4],[5,8]]}), 1, 2., 5., 3.5),
        (json!({"stops":[[0,1],[1,2],[1,4],[5,8]]}), 2, 1., 4., 2.),
        (json!({"stops":[[0,1],[5,2],[5,4]]}), 2, 5., 4., 2.),
        (json!({"type":"interval","stops":[[0,2],[-0.0,4],[5,8]]}), 1, 0., 2., 4.),
    ] {
        let mut style = json!({"version":8,"sources":{"r":{"type":"vector","tiles":["x"]}},
            "layers":[{"id":"road","type":"line","source":"r","source-layer":"r","paint":{"line-width":f}}]});
        let document = Style::parse(style.clone()).unwrap();
        let width = document.layers()[0].paint("line-width");
        assert_eq!(width.evaluate(&EvalContext::at_zoom(z)).as_f64(), Some(expected));
        let errors = convert_function(&f, &number_spec()).unwrap_err();
        assert_eq!(errors[0].path, format!("stops[{index}][0]"));
        let compiled = compile_property_expression(&f, &number_spec(), None).unwrap();
        assert_eq!(compiled.evaluate(&EvalContext::at_zoom(z)).as_f64(), Some(converted));
        migrate(&mut style);
        assert_eq!(style["layers"][0]["paint"]["line-width"], f);
    }
}

#[test]
fn conversion_rejects_invalid_parameters_and_invalid_generated_expressions() {
    use ml_style_vm::convert_function;
    for (f, path) in [
        (json!({}), "stops"),
        (json!({"stops":[]}), "stops"),
        (json!({"stops":[[1]]}), "stops[0]"),
        (json!({"type":"unknown","stops":[[1,2]]}), "type"),
        (json!({"type":"identity"}), "property"),
        (json!({"stops":[[2,4],[1,3]]}), "stops[1][0]"),
        (json!({"stops":[[1,0.0],[1,-0.0]]}), "stops[1][0]"),
        (json!({"type":"categorical","property":"p","stops":[[1,2],[3,4],[1.0,5]]}), "stops[2][0]"),
        (
            json!({"property":"p","stops":[[{"zoom":1,"value":0},2],[{"zoom":2,"value":0},4],[{"zoom":1.0,"value":-0.0},3]]}),
            "stops[2][0]",
        ),
    ] {
        assert_eq!(convert_function(&f, &number_spec()).unwrap_err()[0].path, path, "{f}");
    }
    assert!(convert_function(&json!({"stops":[[0,"bad"],[1,"oops"]]}), &number_spec()).is_err());
}

#[test]
fn template_tokens_distinguish_missing_and_explicit_null() {
    let f = feature(json!({"x":null}));
    assert_eq!(resolve_tokens(&f.properties, "{x}"), "null");
    assert_eq!(resolve_tokens(&f.properties, "{missing}"), "");
    assert_eq!(resolve_tokens(&f.properties, "{x}/{missing}"), "null/");
}

#[test]
fn invalid_enum_outputs_report_the_error_before_fallback() {
    let spec = json!({"type":"enum","values":{"a":{},"b":{}},"default":"b",
        "property-type":"data-driven","expression":{"interpolated":false,"parameters":["zoom","feature"]}});
    let data = feature(json!({"p":"unknown"}));
    let ctx = EvalContext::new(&data);
    for input in [json!(["get", "p"]), json!({"type":"identity","property":"p"})] {
        let expr = ml_style_vm::compile_property_expression(&input, &spec, None).unwrap();
        let mut scan = expr.scan();
        let error = expr.try_evaluate(&ctx).unwrap_err();
        assert!(error.path.is_empty());
        assert_eq!(error.message, r#"Expected value to be one of "a", "b", but found "unknown" instead."#);
        assert_eq!(scan.try_evaluate(&ctx).unwrap_err(), error);
        assert_eq!(expr.evaluate(&ctx).as_str(), Some("b"));
        assert_eq!(scan.evaluate(&ctx).as_str(), Some("b"));
    }
}
