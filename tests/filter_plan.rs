use ml_style_eval::{
    EvalCtx, Expression, Feature, FilterPlan, Properties, TagTable, Value, compile_filter, create_expression,
};
use serde_json::{Value as Json, json};
use std::sync::Arc;

fn filter(expression: Json) -> Expression {
    compile_filter(&expression, None).unwrap()
}

fn feature(props: Json) -> Feature {
    let Value::Object(values) = Value::from_json(&props) else { unreachable!() };
    Feature { properties: Properties::Object(values), ..Default::default() }
}

fn verify(plan: &FilterPlan, filters: &[Arc<Expression>], ctx: &mut EvalCtx) -> usize {
    let mut actual = vec![true; filters.len()];
    let fast = plan.evaluate(ctx, &mut actual);
    let expected = filters.iter().map(|f| matches!(f.evaluate(ctx), Value::Bool(true))).collect::<Vec<_>>();
    assert_eq!(actual, expected, "at zoom {} on {:?}", ctx.globals.zoom, ctx.feature);
    fast
}

#[test]
fn selected_steps_compile_even_with_unsupported_inactive_arms() {
    let a = filter(json!(["step", ["zoom"], [">", ["pitch"], 20], 12, ["has", "code"], 16, false]));
    let b =
        filter(json!(["all", ["has", "code"], ["step", ["zoom"], false, 14, ["==", ["get", "code"], 3], 17, true]]));
    let filters = [a, b].map(Arc::new);
    let plan = FilterPlan::compile(&filters, 15.);
    assert_eq!(plan.zoom_range(), 14.0..16.0);
    let f = feature(json!({"code":3}));
    let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
    ctx.globals.pitch = 40.;
    for z in [11., 12., 14f64.next_down(), 14., 15.75, 16f64.next_down(), 16., 17., f64::NAN] {
        ctx.globals.zoom = z;
        assert_eq!(verify(&plan, &filters, &mut ctx), if (14.0..16.0).contains(&z) { 2 } else { 0 });
    }
    ctx.feature = None;
    ctx.globals.zoom = 15.;
    assert_eq!(verify(&plan, &filters, &mut ctx), 0);
}

#[test]
fn dispatch_uses_necessary_conditions_anywhere_and_preserves_order() {
    let expressions = [
        filter(json!(["all", ["has", "a"], ["==", ["get", "kind"], 0]])),
        filter(json!(["==", "kind", "0"])),
        filter(json!(["any", ["==", ["get", "kind"], "other"], ["has", "b"]])),
        filter(json!(["==", false, ["get", "kind"]])),
        filter(json!(["==", ["get", "kind"], null])),
        filter(json!(["all", ["has", "kind"], ["==", ["get", "kind"], null]])),
        filter(json!(["all", ["==", ["get", "kind"], 0], ["==", ["get", "kind"], 2]])),
        filter(json!(["==", ["get", ["string", ["get", "attr"]]], "x"])),
        filter(json!(["==", ["get", "kind"], 0])),
    ];
    let filters = expressions.map(Arc::new);
    let plan = FilterPlan::compile(&filters, 8.);
    assert_eq!(plan.dispatch_key(), Some("kind"));
    for props in [
        json!({}),
        json!({"kind":null}),
        json!({"kind":"0","attr":"name","name":"x"}),
        json!({"kind":0,"a":null}),
        json!({"kind":-0.0}),
        json!({"kind":false,"b":1}),
        json!({"kind":1}),
        json!({"kind":"other"}),
        json!({"kind":[]}),
    ] {
        let f = feature(props);
        let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
        assert!(verify(&plan, &filters, &mut ctx) >= 4);
    }
    // A repeated MVT key uses the last valid value.
    let table = TagTable {
        keys: vec!["kind".into()],
        values: vec![Value::Number(0.), Value::str("0")],
        tags: vec![0, 0, 0, 1, 0, 99],
    };
    let f = Feature { properties: Properties::Tags(Arc::new(table), 0, 6), ..Default::default() };
    verify(&plan, &filters, &mut EvalCtx { feature: Some(&f), ..Default::default() });
}

#[test]
fn runtime_state_guard_failures_and_defaults_stay_local() {
    let stateful = json!(["==", ["get", "kind"], ["global-state", "target"]]);
    let expressions = [
        compile_filter(&stateful, None).unwrap(),
        compile_filter(&stateful, Some(&json!({"target":"a"}))).unwrap(),
        compile_filter(&stateful, Some(&json!({"target":"b"}))).unwrap(),
        filter(json!(["==", "kind", "c"])),
        filter(json!(["any", [">", ["number", ["get", "n"]], 0], true])),
        filter(json!(["has", "ok"])),
        create_expression(
            &json!(["all", [">", ["number", ["get", "n"]], 0], false]),
            &json!({"type":"boolean","default":true}),
            None,
        )
        .unwrap(),
    ];
    let filters = expressions.map(Arc::new);
    let plan = FilterPlan::compile(&filters, 12.);
    assert_eq!(plan.dispatch_key(), Some("kind"));
    for props in [json!({"kind":"a","n":1}), json!({"kind":"b","n":"oops","ok":true}), json!({"kind":"c"})] {
        let f = feature(props);
        let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
        for target in ["a", "b", "c"] {
            let Value::Object(state) = Value::from_json(&json!({"target": target})) else { unreachable!() };
            ctx.globals.global_state = Some(state);
            verify(&plan, &filters, &mut ctx);
        }
    }
}

#[test]
fn continuous_zoom_and_large_batches() {
    let expressions: Vec<_> =
        (0..75).map(|i| filter(json!(["all", [">=", ["zoom"], i % 4], ["has", format!("k{i}")]]))).collect();
    let filters: Vec<_> = expressions.into_iter().map(Arc::new).collect();
    let f = feature(json!({"k0":true,"k29":false,"k32":0,"k74":null}));
    let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
    for zoom in [2., f64::NAN, f64::INFINITY] {
        let plan = FilterPlan::compile(&filters, zoom);
        if zoom.is_finite() {
            assert_eq!(plan.zoom_range(), 2.0..2f64.next_up());
        }
        for z in [2f64.next_down(), 2., 2f64.next_up(), 4.] {
            ctx.globals.zoom = z;
            let n = verify(&plan, &filters, &mut ctx);
            if z == zoom {
                assert!(n > 31);
            } else {
                assert_eq!(n, 0);
            }
        }
    }
    assert_eq!(FilterPlan::compile(&[], 1.).evaluate(&mut ctx, &mut []), 0);
}

#[test]
fn planned_batches_dispatch_step_filters() {
    let exprs = [0, 1, 2, 3, 4, 5].map(|i| {
        let rank = json!(["step", ["number", ["get", "x"]], 0, 2, 1, 5, 2, 10, 3, 15, 4]);
        filter(json!(["all", ["==", ["get", "kind"], i % 3], [(if i < 3 { ">" } else { "<" }), rank, 1]]))
    });
    let filters = exprs.map(Arc::new);
    let plan = FilterPlan::compile(&filters, 12.);
    let f = feature(json!({"x":1,"kind":2}));
    let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
    assert_eq!(verify(&plan, &filters, &mut ctx), 6);
}

#[test]
fn plan_outlives_its_document_and_releases_filters() {
    let (plan, weak) = {
        let doc = ml_style_eval::style::Document::parse(json!({"version":8,"layers":[
            {"id":"a","type":"line","source":"v","filter":["step",["zoom"],false,12,["has","code"]]},
            {"id":"b","type":"line","source":"v","filter":["has","name"]}
        ]}));
        let filters: Vec<_> = doc.layers.iter().filter_map(|l| l.filter.clone()).collect();
        (FilterPlan::compile(&filters, 15.), Arc::downgrade(&filters[0]))
    };
    assert_eq!(weak.strong_count(), 1);
    let f = feature(json!({"code": 1}));
    let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
    let mut out = [true; 2];
    for z in [15., 11., 12.] {
        ctx.globals.zoom = z;
        plan.evaluate(&mut ctx, &mut out);
        assert_eq!(out, [z >= 12., false]);
    }
    drop(plan);
    assert!(weak.upgrade().is_none());
}

#[test]
fn overlapping_lists_dispatch_once_and_keep_residual_checks() {
    let mut filters = Vec::new();
    for start in [0, 64, 200, 300] {
        let values: Vec<_> = (start..start + 80).collect();
        filters.push(Arc::new(filter(json!(["all", ["in", ["get", "code"], ["literal", values]], ["has", "ok"]]))));
    }
    filters.push(Arc::new(filter(json!(["==", ["get", "code"], 70]))));
    filters.push(Arc::new(filter(json!(["has", "other"]))));
    let plan = FilterPlan::compile(&filters, 12.);
    assert_eq!(plan.dispatch_key(), Some("code"));
    for code in [json!(70), json!(0), json!(214), json!(500), json!("70"), json!(null), json!([])] {
        for props in [json!({"code":code,"other":true}), json!({"code":code,"ok":false})] {
            let f = feature(props);
            let mut ctx = EvalCtx { feature: Some(&f), ..Default::default() };
            ctx.globals.zoom = 12.;
            verify(&plan, &filters, &mut ctx);
        }
    }
}
