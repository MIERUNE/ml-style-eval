use ml_style_eval::{
    EvalCtx, Feature, LegacyFunction, Properties, Value, compile_expression, convert_function, convert_token_string,
    style::resolve_tokens,
};
use serde_json::{Value as Json, json};

fn feature(properties: Json) -> Feature {
    let Value::Object(map) = Value::from_json(&properties) else { unreachable!() };
    Feature::new(Properties::Object(map))
}

#[test]
fn interleaved_composite_stops_keep_both_axes_and_their_bases() {
    let spec = json!({"type":"number","expression":{"interpolated":true},"default":-1});
    let function = json!({"property":"rank","base":2,"stops":[
        [{"zoom":2,"value":0},0], [{"zoom":4,"value":0},30],
        [{"zoom":2,"value":2},20], [{"zoom":4,"value":2},50]
    ]});
    let compiled = LegacyFunction::new(&function, &spec).unwrap();
    let data = feature(json!({"rank":1}));
    assert!(compiled.is_composite());
    assert_eq!(compiled.zoom_curve().0, [2., 4.]);
    // Linear feature interpolation, exponential zoom interpolation at the midpoint.
    for (zoom, expected) in [(1., 10.), (2., 10.), (3., 20.), (4., 40.), (8., 40.)] {
        assert_eq!(compiled.evaluate(&EvalCtx::at_zoom(zoom).with_feature(&data)).as_f64(), Some(expected));
    }
    assert_eq!(compiled.evaluate(&EvalCtx::at_zoom(3.)).as_f64(), Some(-1.));
    // Expression conversion always uses linear zoom interpolation here.
    assert_eq!(
        convert_function(&function, &spec),
        json!([
            "interpolate",
            ["linear"],
            ["zoom"],
            2,
            ["interpolate", ["linear"], ["number", ["get", "rank"]], 0, 0, 2, 20],
            4,
            ["interpolate", ["linear"], ["number", ["get", "rank"]], 0, 30, 2, 50]
        ])
    );
}

#[test]
fn duplicate_and_unsorted_stops_keep_the_original_lookup_order() {
    let spec = json!({"type":"number","default":-1});
    for (rows, zoom, expected) in [
        (json!([]), 1., -1.),
        (json!([[2, 7]]), 5., 7.),
        (json!([[0, 1], [2, 4], [2, 5], [4, 9]]), 2., 5.),
        (json!([[0, 1], [3, 4], [1, 5], [4, 9]]), 3., 5.),
    ] {
        let f = LegacyFunction::new(&json!({"type":"interval","stops":rows}), &spec).unwrap();
        assert_eq!(f.evaluate(&EvalCtx::at_zoom(zoom)).as_f64(), Some(expected));
    }
    let one = json!({"stops":[[3,[1,2]]]});
    assert_eq!(convert_function(&one, &spec), json!(["step", ["zoom"], ["literal", [1, 2]], 0, ["literal", [1, 2]]]));
}

#[test]
fn categorical_keys_distinguish_types_and_missing_properties() {
    let spec = json!({"type":"string", "default":"spec"});
    for (key, other) in [(json!(true), json!("true")), (json!(2), json!("2")), (json!("2"), json!(2))] {
        let input = json!({"type":"categorical","property":"k","default":"unknown","stops":[[key,"match"]]});
        let f = LegacyFunction::new(&input, &spec).unwrap();
        let evaluate = |data: Json| f.evaluate(&EvalCtx::at_zoom(0.).with_feature(&feature(data))).to_js_string();
        assert_eq!(evaluate(json!({"k":key})), "match");
        assert_eq!(evaluate(json!({"k":other})), "unknown");
        assert_eq!(evaluate(json!({})), "unknown");
    }
}

#[test]
fn numeric_categories_keep_last_stop_and_legacy_mixed_keys() {
    let spec = json!({"type":"number", "default":-1});
    for (stops, cases) in [
        (json!([[0, 1], [-0.0, 2], [0.25, 3], [1e21, 4]]), [(json!(0), 2.), (json!(0.25), 3.), (json!(1e21), 4.)]),
        (json!([[0, 1], ["0", 2], ["1e+21", 3], ["01", 4]]), [(json!(-0.0), 2.), (json!(1e21), 3.), (json!(1), -1.)]),
    ] {
        let input = json!({"type":"categorical", "property":"k", "stops":stops});
        let f = LegacyFunction::new(&input, &spec).unwrap();
        for (key, expected) in cases {
            let data = feature(json!({"k":key}));
            assert_eq!(f.evaluate(&EvalCtx::at_zoom(0.).with_feature(&data)).as_f64(), Some(expected), "{key}");
        }
    }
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

#[test]
fn padding_blends_all_sides_and_unequal_typed_arrays_keep_the_lower_stop() {
    for (ty, lower, upper, expected) in [
        ("padding", json!([0, 2]), json!([4, 6, 8, 10]), "[2,4,4,6]"),
        ("numberArray", json!([1, 2]), json!([3]), "[1,2]"),
        ("colorArray", json!(["red"]), json!(["blue", "green"]), r#"[{"r":1,"g":0,"b":0,"a":1}]"#),
    ] {
        let spec = json!({"type":ty,"expression":{"interpolated":true}});
        let input = json!({"type":"exponential","stops":[[0,lower],[2,upper]]});
        let function = LegacyFunction::new(&input, &spec).unwrap();
        assert_eq!(function.evaluate(&EvalCtx::at_zoom(1.)).to_js_string(), expected, "{ty}");
    }
}
