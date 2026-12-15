use ml_style_eval::{
    CanonicalTileId, EvalCtx, Feature, LineProgram, PartialLinePlan, Properties, Value,
    style::{Document, Paint},
};
use serde_json::{Value as Json, json};

fn document(paint: Json) -> Document {
    Document::parse_lenient(json!({"version": 8, "layers": [{"id": "roads", "type": "line", "paint": paint}]}))
}

fn feature(props: Json) -> Feature {
    let Value::Object(o) = Value::from_json(&props) else { unreachable!() };
    Feature::new(Properties::Object(o))
}

fn compare(doc: &Document, missing: usize, features: &[Feature]) {
    use Paint::*;
    let layer = &doc.layers()[0];
    assert!(LineProgram::build(layer).is_none());
    let mut partial = LineProgram::build_partial(layer).unwrap();
    assert_eq!(partial.individual_count(), missing);
    for zoom in [0., 3.5, 8., 15., 3.5] {
        for f in features {
            let ctx = EvalCtx::at_zoom(zoom).with_feature(f);
            let values = partial.evaluate(&ctx).unwrap();
            let reference = |key: Paint| layer.paint(key).evaluate(&ctx);
            let expected = [LineOpacity, LineWidth, LineGapWidth, LineOffset, LineBlur]
                .map(|k| reference(k).as_f64().unwrap().to_bits());
            assert_eq!(
                [values.opacity, values.width, values.gap, values.offset, values.blur].map(f64::to_bits),
                expected
            );
            let (Value::Color(a), Value::Color(b)) = (values.color, reference(LineColor)) else { panic!() };
            assert_eq!(a, &b);
        }
    }
}

#[test]
fn fused_line_uses_custom_defaults_for_null_declarations() {
    use ml_style_eval::style::{Declared, StyleCompiler};
    let spec = json!({"paint_line": {
        "line-opacity": {"type":"number", "default":0.75},
        "line-width": {"type":"number", "property-type":"data-driven", "default":3},
        "line-gap-width": {"type":"number", "default":2},
        "line-offset": {"type":"number", "default":-1},
        "line-blur": {"type":"number", "default":0.5},
        "line-color": {"type":"color", "default":"red"}
    }});
    let style = json!({"layers":[{"id":"road","type":"line","paint":{
        "line-width":["number",["get","w"]], "line-gap-width":null, "line-color":null
    }}]});
    let compiler = StyleCompiler::with_spec(&style, &spec);
    let (layers, diagnostics) = compiler.compile_with_diagnostics();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let layer = &layers[0];
    assert_eq!(layer.paint_properties().declared(Paint::LineGapWidth), Some(Declared::Null));
    assert!(!layer.paint_properties().is_set(Paint::LineGapWidth));
    let program = LineProgram::build(layer).unwrap();
    let values = program.evaluate(&EvalCtx::at_zoom(5.).with_feature(&feature(json!({"w":7})))).unwrap();
    assert_eq!([values.opacity, values.width, values.gap, values.offset, values.blur], [0.75, 7., 2., -1., 0.5]);
    assert_eq!(values.color.to_js_string(), "rgba(255,0,0,1)");
}

#[test]
fn partial_plan_owns_inputs_and_keeps_scan_colors_independent() {
    fn shareable<T: Send + Sync>() {}
    shareable::<PartialLinePlan>();
    let doc = document(json!({
        "line-width": ["number", ["get","w"]],
        "line-color": ["interpolate-lab", ["linear"], ["zoom"], 0, "red", 8, "blue"]
    }));
    let plan = PartialLinePlan::build(&doc.layers()[0]).unwrap();

    drop(doc);
    let mut a = plan.scan();
    let mut b = plan.scan();
    let f = feature(json!({"w":3}));
    let red = a.evaluate(&EvalCtx::at_zoom(0.).with_feature(&f)).unwrap();
    let blue = b.evaluate(&EvalCtx::at_zoom(8.).with_feature(&f)).unwrap();
    assert_ne!(red.color.to_json(), blue.color.to_json());
    assert_eq!(a.evaluate(&EvalCtx::at_zoom(8.).with_feature(&f)).unwrap().color.to_json(), blue.color.to_json());
}

#[test]
fn partial_scan_passes_tile_to_individual_properties() {
    let doc = document(json!({
        "line-width": ["number", ["get","w"]],
        "line-opacity": ["number", ["get","alpha"]],
        "line-offset": ["case", ["within", {"type":"Polygon","coordinates":[[[-5,-5],[5,-5],[5,5],[-5,5],[-5,-5]]]}], 2, 0]
    }));
    let plan = PartialLinePlan::build(&doc.layers()[0]).unwrap();
    let mut scan = plan.scan();
    assert_eq!(scan.individual_count(), 1);
    let mut f = feature(json!({"w":3,"alpha":0.5}));
    f.geom_type = Some("LineString");
    f = f.with_geometry(vec![vec![[4096., 4096.], [4097., 4097.]]]);
    for (z, expected) in [(0, 2.), (1, 0.), (0, 2.)] {
        let tile = CanonicalTileId { z, x: 0, y: 0 };
        let values = scan.evaluate(&EvalCtx::at_zoom(5.).with_feature(&f).with_canonical(tile)).unwrap();
        assert_eq!(values.offset, expected);
    }
}

#[test]
fn compiled_ramp_keeps_transparent_endpoints_and_runtime_guards() {
    let doc = document(json!({
        "line-width": ["number", ["get","w"]],
        "line-color": ["interpolate-lab", ["linear"], ["zoom"], 0, "#ff000000", 8, "#0044ff80", 14, "white"]
    }));
    compare(&doc, 0, &[feature(json!({"w":2}))]);
    let mut partial = LineProgram::build_partial(&doc.layers()[0]).unwrap();
    assert!(partial.evaluate(&EvalCtx::at_zoom(3.).with_feature(&feature(json!({})))).is_none());
    assert_eq!(partial.evaluate(&EvalCtx::at_zoom(3.).with_feature(&feature(json!({"w":5})))).unwrap().width, 5.);
}

#[test]
fn partial_line_evaluates_only_the_unsupported_properties_individually() {
    let doc = document(json!({
        "line-opacity": ["match",["coalesce",["get","x"],0],1,0.2,1],
        "line-width": ["number",["get","w"]],
        "line-blur": ["length",["string",["get","name"]]],
        "line-color": ["to-color", ["get", "paint"]]
    }));
    compare(
        &doc,
        2,
        &[
            feature(json!({"x":1,"w":3,"name":"road","paint":"red"})),
            feature(json!({"x":null,"w":5,"name":"川","paint":"blue"})),
            feature(json!({"w":2})),
        ],
    );
}

#[test]
fn rejected_width_releases_slots_for_later_properties() {
    let mut width = vec![json!("+")];
    width.extend((0..17).map(|i| json!(["number", ["get", format!("x{i}")], 1])));
    let doc = document(json!({
        "line-opacity": ["number", ["get", "alpha"]],
        "line-width": width,
        "line-offset": ["number", ["get", "offset"]]
    }));
    compare(&doc, 1, &[feature(json!({"alpha":0.75,"x3":4,"offset":-3}))]);
}

#[test]
fn partial_line_respects_the_combined_operation_limit() {
    let labels: Vec<_> = (0..64).collect();
    let mut paint = json!({});
    for (i, key) in ["line-opacity", "line-width", "line-gap-width", "line-offset", "line-blur"].iter().enumerate() {
        paint[*key] = json!(["match", ["get", "x"], labels, i as f64 / 5., 1]);
    }
    let doc = document(paint);
    let plan = LineProgram::build_partial(&doc.layers()[0]).unwrap();
    assert!(plan.individual_count() > 0);
    compare(&doc, plan.individual_count(), &[feature(json!({"x":63})), feature(json!({"x":"63"}))]);
}

#[test]
fn numeric_and_partial_scans_follow_the_current_feature_state() {
    let doc = document(json!({
        "line-width": ["number", ["get","w"]],
        "line-opacity": ["number", ["get","alpha"]],
        "line-offset": ["number", ["feature-state","offset"], 2]
    }));
    let layer = &doc.layers()[0];
    let prop = layer.paint(Paint::LineOffset);
    let mut numeric = prop.number_evaluator();
    let mut fixed = prop.number_evaluator_at_zoom(5.);
    let mut partial = LineProgram::build_partial(layer).unwrap();
    let plan = layer.prepare_properties([Paint::LineOffset]).unwrap();
    let mut scan = plan.scan(5.);
    let f = feature(json!({"w":3, "alpha":0.5}));
    let Value::Object(state) = Value::from_json(&json!({"offset":8})) else { unreachable!() };
    for (state, expected) in [(None, 2.), (Some(state.as_ref()), 8.), (None, 2.)] {
        let mut ctx = EvalCtx::at_zoom(5.).with_feature(&f);
        ctx.set_feature_state(state);
        assert_eq!(prop.evaluate(&ctx).as_f64(), Some(expected));
        assert_eq!(scan.evaluate(&ctx)[0].as_f64(), Some(expected));
        assert_eq!(numeric.evaluate(&ctx), Some(expected));
        assert_eq!(fixed.evaluate(&ctx), Some(expected));
        assert_eq!(partial.evaluate(&ctx).unwrap().offset, expected);
    }
    let empty = EvalCtx::at_zoom(5.);
    assert_eq!(numeric.evaluate(&empty), prop.evaluate(&empty).as_f64());
    assert!(partial.evaluate(&empty).is_none());
}
