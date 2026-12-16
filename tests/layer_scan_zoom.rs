use ml_style_eval::{
    EvalCtx,
    plan::LayerPlan,
    style::{Paint, StyleCompiler},
};
use serde_json::json;

#[test]
fn tile_filter_and_display_paint_use_independent_zooms() {
    let style = json!({"version":8,"layers":[
        {"id":"roads","type":"line","source":"roads",
         "filter":["step",["zoom"],false,12,true],
         "paint":{"line-width":["interpolate",["linear"],["zoom"],10,2,14,10]}}
    ]});
    let layers = StyleCompiler::new(&style).compile_filtered();
    assert!(layers[0].layer().filter().is_some());
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
    let mut display_scan = plan.scan(11.);
    let mut scan = plan.scan(11.);
    let feature = ml_style_eval::Feature::default();
    let mut ctx = EvalCtx::default().with_feature(&feature);
    for (display, tile, expected) in
        [(11., 12., Some(4.)), (13., 11., None), (13., 12., Some(8.)), (11., 12., Some(4.))]
    {
        ctx.globals.zoom = display;
        let mut results = Vec::new();
        scan = scan.with_filter_zoom(tile);
        scan.evaluate(&ctx, |_, values| results.push(values[0].as_f64().unwrap()));
        assert_eq!(results, expected.as_slice());
        // A lookup callback forces the ordered, one-feature-at-a-time fallback.
        for bulk_ctx in [&ctx, &EvalCtx::at_zoom(display).with_image_lookup(&|_| false)] {
            let mut bulk = vec![];
            scan.evaluate_many(bulk_ctx, std::slice::from_ref(&feature), |i, layer, row| {
                assert_eq!((i, layer), (0, 0));
                bulk.push(row[0].as_f64().unwrap());
            });
            assert_eq!(bulk, results);
        }
        assert_eq!(ctx.globals.zoom, display);
        results.clear();
        display_scan.evaluate(&ctx, |_, values| results.push(values[0].as_f64().unwrap()));
        assert_eq!(results, if display >= 12. { vec![8.] } else { vec![] });
    }
}

#[test]
fn mixed_selection_preserves_order_and_rebinds_tags_with_or_without_sharing() {
    use ml_style_eval::{
        Feature, Properties, TagTable, Value,
        style::{Document, Layout, Property},
    };
    use std::sync::Arc;
    let doc = Document::parse_lenient(json!({"version":8,"layers":[
        {"id":"points","type":"circle","source":"points",
         "layout":{"circle-sort-key":["number",["get","rank"]]},
         "paint":{"circle-radius":["number",["get","radius"]]}}
    ]}));
    let layer = &doc.layers()[0];
    let paint = Property::Paint(Paint::CircleRadius);
    let layout = Property::Layout(Layout::CircleSortKey);
    for selection in [vec![paint, layout], vec![paint, layout, paint]] {
        let plan = layer.prepare_properties(selection.clone()).unwrap();
        let mut scan = plan.scan(12.);
        for (radius, rank) in [(2., 7.), (4., 8.), (2., 7.)] {
            let table = Arc::new(TagTable::new(
                vec!["radius".into(), "rank".into()],
                vec![Value::Number(radius), Value::Number(rank)],
                vec![0, 0, 1, 1, 0, 1, 1, 0],
            ));
            for (start, r, k) in [(0, radius, rank), (4, rank, radius), (0, radius, rank)] {
                let feature = Feature::new(Properties::tags(table.clone(), start..start + 4));
                let mut ctx = EvalCtx::default().with_feature(&feature);
                ctx.globals.zoom = 12.;
                let row = scan.evaluate(&ctx);
                assert_eq!(row.len(), selection.len());
                for (v, want) in row.iter().zip([r, k, r]) {
                    assert_eq!(v.as_f64(), Some(want));
                }
            }
        }
    }
}

#[test]
fn bulk_indices_survive_chunk_boundaries_and_switches_to_single_evaluation() {
    use ml_style_eval::{Feature, Properties, TagTable, Value};
    use std::sync::Arc;
    let style = json!({"layers":[
        {"id":"a","type":"line","filter":["==",["get","k"],1],"paint":{"line-width":3}},
        {"id":"b","type":"line","filter":["==",["get","k"],2],"paint":{"line-width":4}},
        {"id":"c","type":"line","paint":{"line-width":5}}
    ]});
    let layers = StyleCompiler::new(&style).compile_filtered();
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
    let mut scan = plan.scan(12.);
    let table = Arc::new(TagTable::new(vec!["k".into()], vec![Value::Number(1.), Value::Number(2.)], vec![0, 0, 0, 1]));
    let features: Vec<_> = (0..16387)
        .map(|i| {
            let start = 2 * (i % 2);
            Feature::new(Properties::tags(table.clone(), start..start + 2))
        })
        .collect();
    let ctx = EvalCtx::at_zoom(12.).with_feature(&features[1]);
    scan.evaluate_many(&ctx, &[], |_, _, _| panic!());
    let mut count = 0;
    scan.evaluate_many(&ctx, &features, |i, layer, values| {
        assert_eq!(i, count / 2);
        assert_eq!(layer, if count % 2 == 0 { i % 2 } else { 2 });
        assert_eq!(values[0].as_f64(), Some(3. + layer as f64));
        count += 1;
    });
    assert_eq!(count, features.len() * 2);
    let mut ids = vec![];
    scan.evaluate(&ctx, |layer, _| ids.push(layer));
    assert_eq!(ids, [1, 2]);
}

#[test]
fn bulk_after_clearing_feature_state() {
    use ml_style_eval::{Feature, Object, Value};
    let style =
        json!({"layers":[{"id":"a","type":"line","paint":{"line-width":["number",["feature-state","width"],2]}}]});
    let layers = StyleCompiler::new(&style).compile_filtered();
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 0.).unwrap();
    let mut scan = plan.scan(0.);
    let f = Feature::default();
    let state = Object::from_iter([("width".into(), Value::Number(7.))]);
    let mut ctx = EvalCtx::new(&f).with_feature_state(&state);
    let mut widths = vec![];
    scan.evaluate(&ctx, |_, v| widths.push(v[0].as_f64()));
    ctx.set_feature_state(None);
    scan.evaluate_many(&ctx, &[Feature::default()], |_, _, v| widths.push(v[0].as_f64()));
    assert_eq!(widths, [Some(7.), Some(2.)]);
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "LayerScan::evaluate_many ignores feature state"))]
fn bulk_flags_stale_feature_state_in_debug_and_ignores_it_in_release() {
    use ml_style_eval::{Feature, Object, Value};
    let style =
        json!({"layers":[{"id":"a","type":"line","paint":{"line-width":["number",["feature-state","width"],2]}}]});
    let layers = StyleCompiler::new(&style).compile_filtered();
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 0.).unwrap();
    let state = Object::from_iter([("width".into(), Value::Number(7.))]);
    let ctx = EvalCtx::default().with_feature_state(&state);
    let mut widths = vec![];
    plan.scan(0.).evaluate_many(&ctx, &[Feature::default()], |_, _, v| widths.push(v[0].as_f64()));
    assert_eq!(widths, [Some(2.)]);
}

#[test]
fn wide_scan_keeps_shared_and_unfiltered_layers_in_input_order() {
    use ml_style_eval::{Feature, Properties, TagTable, Value};
    use std::sync::Arc;
    let layers: Vec<_> = (0..137)
        .map(|i| {
            let mut layer = json!({"id":i.to_string(),"type":"line","paint":{"line-width":i+1}});
            if i % 31 != 0 {
                layer["filter"] = json!(["==", ["get", "k"], i % 19]);
            }
            layer
        })
        .collect();
    let style = json!({"layers":layers});
    let layers = StyleCompiler::new(&style).compile_filtered();
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
    let mut scan = plan.scan(12.);
    let table = Arc::new(TagTable::new(
        vec!["k".into()],
        (0..20).map(|i| Value::Number(i as f64)).collect(),
        (0..20).flat_map(|i| [0, i]).collect(),
    ));
    let features: Vec<_> = (0..2001)
        .map(|i| {
            let start = 2 * (i % 20);
            Feature::new(Properties::tags(table.clone(), start..start + 2))
        })
        .collect();
    let ctx = EvalCtx::at_zoom(12.);
    let mut actual = Vec::new();
    scan.evaluate_many(&ctx, &features, |i, l, v| actual.push((i, l, v[0].as_f64().unwrap())));
    let expected: Vec<_> = (0..features.len())
        .flat_map(|i| {
            (0..layers.len()).filter(move |l| l % 31 == 0 || l % 19 == i % 20).map(move |l| (i, l, (l + 1) as f64))
        })
        .collect();
    assert_eq!(actual, expected);
    for (i, feature) in features.iter().enumerate().take(20) {
        let mut one = vec![];
        scan.evaluate(&EvalCtx::at_zoom(12.).with_feature(feature), |l, _| one.push(l));
        assert!(one.into_iter().eq(expected.iter().filter(|e| e.0 == i).map(|e| e.1)));
    }
}
