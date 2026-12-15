use ml_style_eval::{EvalCtx, Feature, Properties, Value, create_expression};
use serde_json::{Value as Json, json};

fn check(input: Json) {
    let e = create_expression(&input, &json!({"type":"number","default":42}), None).unwrap();
    for zoom in [-1., -0., 0., 0.25, 1., 2.5, 3., 6., f64::NAN, f64::INFINITY] {
        let p = e.prepare_zoom(zoom);
        for obj in [json!({"v":-0.0}), json!({"v":4.5}), json!({"v":"x"}), json!({})] {
            let Value::Object(o) = Value::from_json(&obj) else { unreachable!() };
            let f = Feature { properties: Properties::Object(o), ..Default::default() };
            let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
            for z in [zoom, zoom.next_up(), 0., -0., 1.5, zoom] {
                ctx.globals.zoom = z;
                assert_eq!(
                    p.evaluate(&mut ctx).as_f64().unwrap().to_bits(),
                    e.evaluate(&mut ctx).as_f64().unwrap().to_bits()
                );
                let result = |r: Result<Value, ml_style_eval::RuntimeError>| r.map(|v| v.as_f64().unwrap().to_bits());
                assert_eq!(
                    result(p.evaluate_without_error_handling(&mut ctx)),
                    result(e.evaluate_without_error_handling(&mut ctx))
                );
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
