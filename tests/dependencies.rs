use ml_style_vm::{
    EvalContext, Kind, Value, analysis::Dependencies as D, compile_expression, compile_filter, style::CompiledLayers,
};
use serde_json::{Value as J, json};
use std::sync::Arc;

fn inputs(input: J) -> D {
    compile_expression(&input, &J::Null, None).unwrap().dependencies()
}

#[test]
fn ordinary_and_explicit_object_reads() {
    for op in ["get", "has"] {
        assert_eq!(inputs(json!([op, "name"])), D::FEATURE_PROPERTIES);
        assert!(inputs(json!([op, "name", ["literal", {"name":"x"}]])).is_empty());
        assert_eq!(inputs(json!([op, "name", ["object", ["global-state", "data"]]])), D::GLOBAL_STATE);
    }
    assert_eq!(inputs(json!(["properties"])), D::FEATURE_PROPERTIES);
    assert!(inputs(json!(["literal", ["zoom"]])).is_empty());
}

#[test]
fn folding_uses_the_selected_overload_and_keeps_errors_lazy() {
    use ml_style_vm::analysis::ExecutionPath;
    for op in ["get", "has"] {
        let literal = json!([op, "key", ["literal", {"key": 3}]]);
        let folded = compile_expression(&literal, &J::Null, None).unwrap();
        assert!(matches!(folded.explain().execution, ExecutionPath::Constant));
        assert!(folded.dependencies().is_empty());
        assert_eq!(inputs(json!([op, "key"])), D::FEATURE_PROPERTIES);
        assert_eq!(inputs(json!([op, "key", ["global-state", "obj"]])), D::GLOBAL_STATE);
    }

    let input = json!(["case", ["has", "bad"], ["error", "bad input"], 7]);
    let expression = compile_expression(&input, &json!({"type":"number"}), None).unwrap();
    assert_eq!(expression.try_evaluate(&EvalContext::default()).unwrap().as_f64(), Some(7.));
    let error = compile_expression(&json!(["error", "deferred"]), &J::Null, None).unwrap();
    assert!(error.dependencies().is_empty());
    assert_eq!(error.try_evaluate(&EvalContext::default()).unwrap_err().message, "deferred");
}

#[test]
fn branches_and_bindings_include_all_potential_inputs() {
    let e = compile_expression(
        &json!([
            "let",
            "selected",
            ["feature-state", "selected"],
            ["case", ["boolean", ["var", "selected"], false], ["zoom"], ["number", ["get", "rank"], 0]]
        ]),
        &J::Null,
        None,
    )
    .unwrap();
    assert_eq!(e.kind(), Kind::Composite);
    assert!(e.is_feature_state_dependent());
    assert_eq!(e.dependencies(), D::FEATURE_STATE | D::FEATURE_PROPERTIES | D::ZOOM);
    assert!(!e.needs_geometry());
}

#[test]
fn non_feature_inputs_can_vary_even_for_constant_kind() {
    for (op, expected) in [
        ("line-progress", D::LINE_PROGRESS),
        ("heatmap-density", D::HEATMAP_DENSITY),
        ("elevation", D::ELEVATION),
        ("accumulated", D::ACCUMULATED),
    ] {
        let e = compile_expression(&json!([op]), &J::Null, None).unwrap();
        assert_eq!(e.kind(), Kind::Constant);
        assert_eq!(e.dependencies(), expected);
    }
    assert_eq!(inputs(json!(["is-supported-script", "abc"])), D::SUPPORTED_SCRIPT);
    let e = compile_expression(&json!(["coalesce", ["image", "a"], ["image", "b"]]), &J::Null, None).unwrap();
    assert_eq!(e.dependencies(), D::AVAILABLE_IMAGES);
    for name in ["a", "b"] {
        let images = [name.to_string()];
        let mut ctx = EvalContext::default();
        ctx = ctx.with_available_images(&images);

        let Value::ResolvedImage(image) = e.evaluate(&ctx) else { panic!() };
        assert_eq!(image.name, name);
    }
    let ctx = EvalContext::default();
    assert_eq!(e.try_evaluate(&ctx).unwrap().as_str(), Some("a"));
    let trailing_null =
        compile_expression(&json!(["coalesce", ["image", "a"], ["image", ""]]), &J::Null, None).unwrap();
    assert!(trailing_null.try_evaluate(&ctx).unwrap().is_null());
}

#[test]
fn spatial_predicates_and_legacy_filters() {
    let polygon = json!({"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]});
    for op in ["within", "distance"] {
        let e = compile_expression(&json!([op, polygon]), &J::Null, None).unwrap();
        assert!(e.needs_geometry());
        assert_eq!(e.dependencies(), D::GEOMETRY_TYPE | D::GEOMETRY);
    }
    for (key, value, expected) in [
        ("$type", json!("Point"), D::GEOMETRY_TYPE),
        ("$id", json!(1), D::FEATURE_ID),
        ("class", json!("park"), D::FEATURE_PROPERTIES),
    ] {
        let e = compile_filter(&json!(["==", key, value]), None).unwrap();
        assert!(!e.needs_geometry());
        assert_eq!(e.dependencies(), expected);
    }
}

#[test]
fn bound_style_and_legacy_properties() {
    let style = json!({"state":{"selected":{"default":"park"}},"layers":[{"type":"line","id":"r",
        "filter":["==",["get","class"],["global-state","selected"]],
        "paint":{"line-width":["interpolate",["linear"],["zoom"],0,1,12,4]}}]});
    let (layers, diagnostics) = CompiledLayers::compile(&style);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let layer = &layers[0];
    assert_eq!(layer.filter().unwrap().dependencies(), D::FEATURE_PROPERTIES | D::GLOBAL_STATE);
    assert_eq!(layer.paint("line-width").dependencies(), D::ZOOM);
    assert!(layer.paint("line-opacity").dependencies().is_empty());
    for (params, expected) in [
        (json!({"stops":[[0,1],[10,4]]}), D::ZOOM),
        (json!({"property":"size","type":"identity"}), D::FEATURE_PROPERTIES),
        (
            json!({"property":"size","stops":[[{"zoom":0,"value":0},1],[{"zoom":10,"value":1},4]]}),
            D::ZOOM | D::FEATURE_PROPERTIES,
        ),
    ] {
        let style = json!({"layers":[{"type":"line","id":"road","paint":{"line-width":params}}]});
        let layers = CompiledLayers::compile(&style).0;
        assert_eq!(layers[0].paint("line-width").dependencies(), expected);
    }
}

#[test]
fn fixed_filter_keys_still_require_literal_feature_reads() {
    let filter =
        |j| compile_filter(&j, None).unwrap().filter_inputs().map(|inputs| (inputs.properties, inputs.geometry_type));
    assert_eq!(
        filter(json!(["all", ["==", "class", "road"], ["==", "$type", "LineString"]])),
        Some((vec![Arc::from("class")], true))
    );
    assert_eq!(filter(json!(["has","x",["literal",{"x":1}]])), Some((vec![], false)));
    assert!(filter(json!(["has", ["string", ["get", "key"]]])).is_none());
    assert!(filter(json!(["has", "x", ["properties"]])).is_none());
    assert!(filter(json!(["==", ["feature-state", "x"], 1])).is_none());
    assert!(filter(json!(["==", "$id", 1])).is_none());
}

#[test]
fn camera_checks_follow_the_layer_even_for_shared_filters() {
    for order in [["line", "symbol"], ["symbol", "line"]] {
        let layers = order.map(|ty| {
            json!({
                "id": ty, "type": ty, "source":"roads",
                "filter": ["all", [">", ["pitch"], 30], ["<", ["bearing"], 0], [">", ["distance-from-camera"], 0]]
            })
        });
        let (layers, errors) = CompiledLayers::compile(&json!({"version":8,"layers":layers}));
        assert_eq!(errors.len(), 1);
        let line = order.iter().position(|ty| *ty == "line").unwrap();
        assert_eq!(errors[0].path, format!("layers[{line}].filter"));
        let filter = layers.iter().find(|l| l.id() == "symbol").unwrap().filter().unwrap();
        assert_eq!(filter.dependencies(), D::PITCH | D::BEARING | D::DISTANCE_FROM_CAMERA);
        let mut ctx = EvalContext::default();
        assert!(!filter.evaluate(&ctx).is_truthy());
        for (pitch, bearing, expected) in [(45., -10., true), (45., 10., false), (15., -10., false)] {
            ctx.set_globals(ctx.globals().clone().with_pitch(pitch));
            ctx.set_globals(ctx.globals().clone().with_bearing(bearing));
            assert!(matches!(filter.evaluate(&ctx), Value::Bool(b) if b == expected));
        }
    }
}

#[test]
fn camera_inputs_are_live_filter_inputs_and_invalid_in_properties() {
    for (op, dep, default, expected) in [
        ("pitch", D::PITCH, 0., 31.5),
        ("bearing", D::BEARING, 0., -12.25),
        ("distance-from-camera", D::DISTANCE_FROM_CAMERA, 1., 0.),
    ] {
        let filter = compile_filter(&json!(["all", ["has", "label"], ["==", [op], 0]]), None).unwrap();
        assert_eq!(filter.dependencies(), D::FEATURE_PROPERTIES | dep);
        assert_eq!(filter.property_keys(), ml_style_vm::analysis::PropertyKeys::Known(["label".into()].into()));
        let input = compile_expression(&json!([op]), &J::Null, None).unwrap();
        let mut ctx = EvalContext::default();
        assert_eq!(input.evaluate(&ctx).as_f64(), Some(default));
        ctx.set_globals(ctx.globals().clone().with_pitch(31.5));
        ctx.set_globals(ctx.globals().clone().with_bearing(-12.25));
        ctx.set_globals(ctx.globals().clone().with_distance_from_camera(0.));
        assert_eq!(input.evaluate(&ctx).as_f64(), Some(expected));

        let style = json!({"layers":[{"id":"label","type":"symbol",
            "layout":{"text-size":["+", 1, [op]]}, "paint":{"text-opacity":[op]}}]});
        let (_, errors) = CompiledLayers::compile(&style);
        assert_eq!(errors.len(), 2);
        assert!(errors.iter().all(|e| e.message.contains("only supported in symbol layer filters")));
    }
}

#[test]
fn camera_angles_use_javascript_zero_fallback() {
    for op in ["pitch", "bearing"] {
        let expr = compile_expression(&json!([op]), &J::Null, None).unwrap();
        for value in [-0., f64::NAN, 0., -45., f64::INFINITY] {
            let mut ctx = EvalContext::default();
            ctx.set_globals(ctx.globals().clone().with_pitch(value).with_bearing(value));
            let expected = if value == 0. || value.is_nan() { 0. } else { value };
            assert_eq!(expr.evaluate(&ctx).as_f64().unwrap().to_bits(), expected.to_bits(), "{op} {value}");
        }
    }
}
