use ml_style_eval::{
    EvalCtx, Feature, LineProgram, PartialLinePlan, Properties, Value,
    style::{Paint, StyleCompiler},
};
use serde_json::{Value as Json, json};

#[test]
fn incomplete_line_reference_declines_all_fast_paths() {
    let style = json!({"layers":[{"type":"line","id":"road"}]});
    let spec = json!({"paint_line":{"line-width":{"type":"number","default":1}}});
    let (layers, issues) = StyleCompiler::with_spec(&style, &spec).compile_with_diagnostics();
    assert!(issues.is_empty(), "{issues:?}");
    let layer = &layers[0];
    assert!(!LineProgram::is_shared(layer));
    assert!(LineProgram::build(layer).is_none());
    assert!(LineProgram::build_at_zoom(layer, 4.).is_none());
    assert!(LineProgram::build_partial(layer).is_none());
    assert!(PartialLinePlan::build(layer).is_none());
}

#[test]
fn numeric_endpoints_use_the_compiled_styles_global_state() {
    let style = json!({"state":{"scale":{"default":3}},"layers":[{"id":"road","type":"line","paint":{
        "line-width":["interpolate",["linear"],["zoom"],0,["number",["get","w"]],10,["number",["global-state","scale"],1]]
    }}]});
    let (layers, issues) = StyleCompiler::new(&style).compile_with_diagnostics();
    assert!(issues.is_empty(), "{issues:?}");
    let p = layers[0].paint(Paint::LineWidth);
    let Value::Object(props) = Value::from_json(&json!({"w":7})) else { unreachable!() };
    let Value::Object(state) = Value::from_json(&json!({"scale":99})) else { unreachable!() };
    let feature = Feature::new(Properties::Object(props));
    let mut numbers = p.number_evaluator_at_zoom(5.);
    for zoom in [5., 6., 5.] {
        let ctx = EvalCtx::at_zoom(zoom).with_feature(&feature).with_global_state(state.clone());
        let expected = p.evaluate(&ctx).as_f64();
        if zoom == 5. {
            assert_eq!(expected, Some(5.));
        }
        assert_eq!(numbers.evaluate(&ctx), expected);
    }
}

#[test]
fn line_batches_do_not_reuse_values_at_another_zoom() {
    use ml_style_eval::TagTable;
    use std::{borrow::Cow, sync::Arc};

    let style = json!({"layers":[{"type":"line","paint":{
        "line-width":["interpolate",["linear"],["zoom"],0,["number",["get","w"]],10,12]
    }}]});
    let layers = StyleCompiler::new(&style).compile();
    let layer = &layers[0];
    let width = layer.paint(Paint::LineWidth);
    assert!(matches!(width.curve().1, Cow::Borrowed([0., 10.])));
    let table = Arc::new(TagTable::new(vec!["w".into()], vec![Value::Number(2.)], vec![0, 0]));
    let feature = Feature::new(Properties::Tags(table, 0, 2));
    let program = LineProgram::build(layer).unwrap();
    let mut batch = program.batch(3.);
    let empty = EvalCtx::at_zoom(3.);
    assert!(program.evaluate(&empty).is_none());
    assert!(batch.evaluate(&empty).is_none());
    for zoom in [3., 7., 3., 7., 3.] {
        let ctx = EvalCtx::at_zoom(zoom).with_feature(&feature);
        let expected = width.evaluate(&ctx).as_f64().unwrap();
        assert_eq!(program.evaluate(&ctx).unwrap().width, expected);
        assert_eq!(batch.evaluate(&ctx).unwrap().width, expected);
    }
}

#[test]
fn partial_and_numeric_evaluation_observe_image_changes() {
    let style = json!({"layers":[{"type":"line","paint":{
        "line-width":["number",["get","w"],1],
        "line-opacity":["number",["get","o"],1],
        "line-blur":["case",["==",["to-string",["coalesce",["image","special"],["image","default"]]],"special"],7,1]
    }}]});
    let (layers, issues) = StyleCompiler::new(&style).compile_with_diagnostics();
    assert!(issues.is_empty(), "{issues:?}");
    let layer = &layers[0];
    let Value::Object(props) = Value::from_json(&json!({"w":5,"o":0.5})) else { unreachable!() };
    let feature = Feature::new(Properties::Object(props));
    let blur = layer.paint(Paint::LineBlur);
    let mut numbers = blur.number_evaluator_at_zoom(4.);
    let mut partial = LineProgram::build_partial(layer).unwrap();
    for available in [false, true, false] {
        let lookup = |name: &str| name == "default" || available;
        let ctx = EvalCtx::at_zoom(4.).with_feature(&feature).with_image_lookup(&lookup);
        let expected = if available { 7. } else { 1. };
        assert_eq!(blur.evaluate(&ctx).as_f64(), Some(expected));
        assert_eq!(numbers.evaluate(&ctx), Some(expected));
        assert_eq!(partial.evaluate(&ctx).unwrap().blur, expected);
    }
}

#[test]
fn every_subset_of_line_properties_is_safe_for_planning() {
    use Paint::*;
    use ml_style_eval::{plan::LayerPlan, style::Key};
    let keys = [LineWidth, LineOpacity, LineColor, LineGapWidth, LineOffset, LineBlur];
    let reference: Json = serde_json::from_str(include_str!("../reference/v8.json")).unwrap();
    let complete = (1 << keys.len()) - 1;
    for mask in 0..=complete {
        let mut spec = json!({"paint_line":{}});
        let mut paint = json!({});
        for (i, key) in keys.iter().enumerate() {
            if mask & (1 << i) != 0 {
                spec["paint_line"][key.name()] = reference["paint_line"][key.name()].clone();
                if *key == LineWidth {
                    paint[key.name()] = json!(["number", ["get", "width"]]);
                }
            }
        }
        let style = json!({"layers":[{"type":"line", "id":"road","paint":paint}]});
        let compiler = StyleCompiler::with_spec(&style, &spec);
        let (layers, diagnostics) = compiler.compile_with_diagnostics();
        assert!(diagnostics.is_empty(), "{mask}: {diagnostics:?}");
        let layer = &layers[0];
        let all = mask == complete;
        assert!(!LineProgram::is_shared(layer));
        assert_eq!(LineProgram::build(layer).is_some(), all);
        assert_eq!(LineProgram::build_at_zoom(layer, 4.).is_some(), all);
        assert_eq!(LineProgram::build_partial(layer).is_some(), all);
        assert_eq!(PartialLinePlan::build(layer).is_some(), all);
        assert_eq!(layer.prepare_properties(keys).is_some(), all);
        assert_eq!(LayerPlan::from_layers(&layers, keys, 4.).is_some(), all);
        let filtered = compiler.compile_filtered();
        assert_eq!(LayerPlan::new(&filtered, keys, 4.).is_some(), all);
        let ctx = EvalCtx::at_zoom(4.);
        let selected = filtered[0].select(&ctx).unwrap();
        for (i, key) in keys.iter().enumerate() {
            assert_eq!(selected.evaluate(*key).is_some(), mask & (1 << i) != 0);
        }
    }
}

#[test]
fn line_progress_is_neither_shared_nor_cached_by_feature() {
    let style = json!({"layers":[
        {"type":"line", "id":"shared", "paint":{"line-opacity":["line-progress"]}},
        {"type":"line", "id":"partial", "paint":{
            "line-opacity":["line-progress"],
            "line-width":["number",["get","width"]],
            "line-offset":["number",["get","offset"]]
        }}
    ]});
    let (layers, issues) = StyleCompiler::new(&style).compile_with_diagnostics();
    assert!(issues.is_empty(), "{issues:?}");
    assert!(!LineProgram::is_shared(&layers[0]));
    let layer = &layers[1];
    assert!(LineProgram::build(layer).is_none());
    let mut partial = LineProgram::build_partial(layer).unwrap();
    let opacity = layer.paint(Paint::LineOpacity);
    let mut numbers = opacity.number_evaluator();
    let Value::Object(props) = Value::from_json(&json!({"width":3,"offset":1})) else { unreachable!() };
    let feature = Feature::new(Properties::Object(props));
    let mut ctx = EvalCtx::at_zoom(8.).with_feature(&feature);
    for progress in [0.25, 0.75, 0.25] {
        ctx.globals.line_progress = Some(progress);
        assert_eq!(opacity.evaluate(&ctx).as_f64(), Some(progress));
        assert_eq!(numbers.evaluate(&ctx), Some(progress));
        assert_eq!(partial.evaluate(&ctx).unwrap().opacity, progress);
    }
}
