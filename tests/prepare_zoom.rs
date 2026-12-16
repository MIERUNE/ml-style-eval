use ml_style_eval::{EvalCtx, Feature, Properties, Value, compile_expression};
use serde_json::{Value as Json, json};

#[test]
fn property_errors_survive_zoom_preparation_and_scanning() {
    use ml_style_eval::style::{Document, Paint};
    let doc = Document::parse(json!({
        "version":8, "sources":{"s":{"type":"vector","url":"local://tiles"}},
        "layers":[{"id":"road","type":"line","source":"s","source-layer":"road","paint":{
            "line-width":["step",["zoom"],2,10,["number",["get","width"]]],
            "line-offset":{"type":"identity","property":"offset","default":3},
            "line-opacity":0.5
        }}]
    }))
    .unwrap();
    let layer = &doc.layers()[0];
    let prepared = doc.prepare_zoom(12.);
    let feature = Feature::default();
    let ctx = EvalCtx::at_zoom(12.).with_feature(&feature);
    let width = layer.paint(Paint::LineWidth);
    let fixed = prepared.property(width);
    let mut scan = fixed.scan();
    let expected = width.as_expression().unwrap().try_evaluate(&ctx).unwrap_err();
    assert_eq!(width.try_evaluate(&ctx).unwrap_err(), expected);
    assert_eq!(fixed.try_evaluate(&ctx).unwrap_err(), expected);
    assert_eq!(scan.try_evaluate(&ctx).unwrap_err(), expected);
    assert_eq!(scan.evaluate(&ctx).as_f64(), Some(1.));
    assert_eq!(scan.try_evaluate(&EvalCtx::at_zoom(9.)).unwrap().as_f64(), Some(2.));
    for (key, n) in [(Paint::LineOpacity, 0.5), (Paint::LineOffset, 3.)] {
        let property = layer.paint(key);
        let fixed = prepared.property(property);
        assert_eq!(property.try_evaluate(&ctx).unwrap().as_f64(), Some(n));
        assert_eq!(fixed.try_evaluate(&ctx).unwrap().as_f64(), Some(n));
        assert_eq!(fixed.scan().try_evaluate(&ctx).unwrap().as_f64(), Some(n));
    }
}

fn check(input: Json) {
    let e = compile_expression(&input, &json!({"type":"number","default":42}), None).unwrap();
    for zoom in [-1., -0., 0., 0.25, 1., 2.5, 3., 6., f64::NAN, f64::INFINITY] {
        let p = e.prepare_zoom(zoom);
        for obj in [json!({"v":-0.0}), json!({"v":4.5}), json!({"v":"x"}), json!({})] {
            let Value::Object(o) = Value::from_json(&obj) else { unreachable!() };
            let f = Feature::new(Properties::Object(o));
            let mut ctx = EvalCtx::default().with_feature(&f);
            for z in [zoom, zoom.next_up(), 0., -0., 1.5, zoom] {
                ctx.globals.zoom = z;
                assert_eq!(p.evaluate(&ctx).as_f64().unwrap().to_bits(), e.evaluate(&ctx).as_f64().unwrap().to_bits());
                let result = |r: Result<Value, ml_style_eval::RuntimeError>| r.map(|v| v.as_f64().unwrap().to_bits());
                assert_eq!(result(p.try_evaluate(&ctx)), result(e.try_evaluate(&ctx)));
            }
        }
    }
}

#[test]
fn fractional_zooms_stops_and_guard_failures() {
    for method in [json!(["linear"]), json!(["exponential", 1.2]), json!(["cubic-bezier", 0.2, 0.4, 0.8, 0.6])] {
        check(json!([
            "let",
            "x",
            ["number", ["get", "v"]],
            [
                "interpolate",
                method,
                ["zoom"],
                -1,
                0,
                1,
                ["var", "x"],
                3,
                ["*", 2, ["var", "x"]],
                6,
                ["error", "bad stop"]
            ]
        ]));
    }
    check(json!(["step", ["zoom"], ["number", ["get", "v"]], 1, ["error", "unselected"], 3, 2]));
    check(json!(["+", ["zoom"], ["number", ["get", "v"]]]));
}

#[test]
fn zoom_reads_in_outputs_are_not_replaced_by_the_interpolation_factor() {
    check(json!(["interpolate", ["linear"], ["zoom"], -2, ["+", ["zoom"], ["get", "v"]], 5, 8]));
    check(json!(["let", "z", ["zoom"], ["step", ["zoom"], ["+", ["var", "z"], ["get", "v"]], 3, 9]]));
}

#[test]
fn multiple_zoom_reads_across_bindings_and_outputs_do_not_share_endpoints() {
    check(json!([
        "let",
        "z",
        ["zoom"],
        ["interpolate", ["linear"], ["zoom"], -2, ["+", ["var", "z"], ["get", "v"]], 5, ["+", ["zoom"], 1]]
    ]));
}
