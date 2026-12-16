use ml_style_eval::{
    EvalCtx, Feature, GlobalState, Properties, Value,
    analysis::Dependencies,
    plan::{FilterPlan, LineProgram},
    style::{Paint, StyleCompiler},
};
use serde_json::json;

#[test]
fn declarations_and_overrides_have_different_shapes() {
    let raw = json!({"scale":{"default":3},"other":{}});
    let defaults = GlobalState::from_declarations(&raw).unwrap();
    assert_eq!(defaults.values().get("scale").unwrap().as_f64(), Some(3.));
    assert!(matches!(defaults.values().get("other"), Some(Value::Null)));
    let values = GlobalState::from_values(&raw).unwrap();
    assert!(matches!(values.values().get("scale"), Some(Value::Object(_))));
    assert!(GlobalState::from_values(&json!([])).is_err());
    assert!(GlobalState::from_declarations(&json!({"scale":3})).is_err());
}

#[test]
fn changing_overrides_preserves_missing_and_explicit_null_across_scans() {
    let style = json!({"state":{"scale":{"default":3},"kind":{"default":"road"}},
    "layers":[{"type":"line","id":"road",
      "filter":["==",["get","kind"],["global-state","kind"]],
      "paint":{
        "line-width":["interpolate",["linear"],["zoom"],0,["number",["get","w"]],10,["number",["global-state","scale"],1]],
        "line-offset":["number",["get","w"]],
        "line-gap-width":["number",["get","w"]],
        "line-blur":["number",["global-state","missing"],8]
    }}]});
    let (layers, issues) = StyleCompiler::new(&style).with_dynamic_global_state().compile_with_diagnostics();
    assert!(issues.is_empty(), "{issues:?}");
    let layer = &layers[0];
    let filter = layer.filter().unwrap();
    let width = layer.paint(Paint::LineWidth);
    assert!(width.dependencies().contains(Dependencies::GLOBAL_STATE));
    assert!(filter.dependencies().contains(Dependencies::GLOBAL_STATE));
    let prepared = width.as_expression().unwrap().prepare_zoom(5.);
    let mut scan = prepared.scan();
    let properties = layer.prepare_properties([Paint::LineWidth]).unwrap();
    let mut props_scan = properties.scan(5.);
    let mut numbers = width.number_evaluator_at_zoom(5.);
    let mut partial = LineProgram::build_partial(layer).unwrap();
    let plan = FilterPlan::compile(std::slice::from_ref(filter), 5.);
    let mut filters = plan.scan();
    let Value::Object(props) = Value::from_json(&json!({"w":7,"kind":"road"})) else { unreachable!() };
    let feature = Feature::new(Properties::Object(props));
    for (state, expected, matches) in [
        (json!({}), 5., true),
        (json!({"scale":99}), 53., true),
        (json!({"kind":"rail"}), 5., false),
        (json!({"scale":null,"kind":null}), 4., false),
        (json!({}), 5., true),
    ] {
        let ctx =
            EvalCtx::at_zoom(5.).with_feature(&feature).with_global_state(GlobalState::from_values(&state).unwrap());
        assert_eq!(width.evaluate(&ctx).as_f64(), Some(expected));
        assert_eq!(scan.evaluate(&ctx).as_f64(), Some(expected));
        assert_eq!(props_scan.evaluate(&ctx)[0].as_f64(), Some(expected));
        assert_eq!(numbers.evaluate(&ctx), Some(expected));
        let line = partial.evaluate(&ctx).unwrap();
        assert_eq!(line.width, expected);
        assert_eq!(line.blur, 8.);
        assert!(matches!(filter.evaluate(&ctx), Value::Bool(b) if b == matches));
        let mut out = [!matches];
        filters.evaluate(&ctx, &mut out);
        assert_eq!(out, [matches]);
        out[0] = !matches;
        plan.evaluate_many(&ctx, std::slice::from_ref(&feature), &mut out);
        assert_eq!(out, [matches]);
    }
}

#[test]
fn standalone_compilers_distinguish_declarations_from_object_values() {
    let input = json!({"vis":{"default":"none"}});
    let declarations = GlobalState::from_declarations(&input).unwrap();
    let values = GlobalState::from_values(&input).unwrap();
    let expr = json!(["global-state", "vis"]);
    let spec = json!({});
    let ctx = EvalCtx::at_zoom(0.).with_global_state(values.clone());
    let read =
        |state| ml_style_eval::compile_expression(&expr, &spec, state).unwrap().try_evaluate(&ctx).unwrap().to_json();
    assert_eq!(read(Some(&declarations)), json!("none"));
    assert_eq!(read(Some(&values)), input["vis"]);
    assert_eq!(read(None), input["vis"]);
}

#[test]
fn shared_tag_rows_keep_each_filters_defaults_across_state_changes() {
    use ml_style_eval::TagTable;
    use std::sync::Arc;

    let filters = ["road", "rail"].map(|kind| {
        let style = json!({"state":{"kind":{"default":kind}}, "layers":[{
            "id":"transport", "type":"line", "filter":["==",["get","kind"],["global-state","kind"]]
        }]});
        StyleCompiler::new(&style).with_dynamic_global_state().compile()[0].filter().unwrap().clone()
    });
    let plan = FilterPlan::compile(&filters, 5.);
    let mut scan = plan.scan();
    let table = Arc::new(TagTable::new(
        vec!["kind".into()],
        ["road", "rail"].map(|kind| Value::from_json(&json!(kind))).into(),
        vec![0, 0, 0, 1],
    ));
    // Alternate road, rail and a missing key within a single dictionary run.
    let features: Vec<_> = (0..96)
        .map(|i| {
            let start = (i % 3) * 2;
            Feature::new(Properties::tags(table.clone(), start..(start + 2).min(4)))
        })
        .collect();
    let mut rows = vec![[false; 2]; features.len()];
    for (overrides, expected) in [
        (json!({}), [[true, false], [false, true], [false, false]]),
        (json!({"kind":"rail"}), [[false, false], [true, true], [false, false]]),
        (json!({"kind":null}), [[false, false], [false, false], [true, true]]),
        (json!({}), [[true, false], [false, true], [false, false]]),
    ] {
        let state = GlobalState::from_values(&overrides).unwrap();
        let ctx = EvalCtx::at_zoom(5.).with_global_state(state.clone());
        plan.evaluate_many(&ctx, &features, rows.as_flattened_mut());
        for (i, (feature, row)) in features.iter().zip(&rows).enumerate() {
            let input = EvalCtx::at_zoom(5.).with_global_state(state.clone()).with_feature(feature);
            let mut single = [false; 2];
            scan.evaluate(&input, &mut single);
            assert_eq!(*row, expected[i % 3]);
            assert_eq!(single, expected[i % 3]);
            for (filter, result) in filters.iter().zip(single) {
                assert!(matches!(filter.evaluate(&input), Value::Bool(b) if b == result));
            }
        }
    }
}

#[test]
fn malformed_declarations_warn_in_styles_but_fail_standalone_conversion() {
    use ml_style_eval::style::{Document, Severity, lint, validate};
    let state = json!({"a":5, "b\"c":null, "empty":{}, "ok":{"default":7}});
    let style = json!({"version":8, "sources":{}, "layers":[], "state":state});
    let errors = GlobalState::from_declarations(&state).unwrap_err();
    assert!(validate(&style).is_empty());
    let diagnostics = lint(&style);
    assert_eq!(errors.len(), 2);
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].path, r#"state["a"]"#);
    assert_eq!(diagnostics[1].path, r#"state["b\"c"]"#);
    for (error, issue) in errors.iter().zip(&diagnostics) {
        assert_eq!(issue.path, format!("state{}", error.path));
        assert_eq!(issue.severity, Severity::Warning);
    }
    let strict = Document::parse(style.clone()).unwrap();
    let (doc, issues) = Document::parse_with_diagnostics(style.clone());
    assert!(issues.is_empty());
    for loaded in [strict, doc, Document::parse_lenient(style)] {
        assert_eq!(loaded.global_state().values().get("ok").unwrap().as_f64(), Some(7.));
        for key in ["a", "b\"c", "empty"] {
            assert!(matches!(loaded.global_state().values().get(key), Some(Value::Null)));
        }
    }
}

#[test]
fn document_snapshot_can_bind_an_independent_filter() {
    let doc = ml_style_eval::style::Document::parse(json!({
        "version": 8, "sources": {}, "layers": [], "state": {"enabled":{"default": true}}
    }))
    .unwrap();
    let filter = ml_style_eval::compile_filter_expression(
        &json!(["==", ["global-state", "enabled"], true]),
        Some(doc.global_state()),
    )
    .unwrap();
    let state = doc.into_parts().global_state;
    let ctx = EvalCtx::default().with_global_state(state);
    assert!(matches!(filter.evaluate(&ctx), Value::Bool(true)));
}
