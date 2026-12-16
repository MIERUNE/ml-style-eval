use ml_style_vm::{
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
    let feature = ml_style_vm::Feature::default();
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
    use ml_style_vm::{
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
    use ml_style_vm::{Feature, Properties, TagTable, Value};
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
    use ml_style_vm::{Feature, Object, Value};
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
    use ml_style_vm::{Feature, Object, Value};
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
    use ml_style_vm::{Feature, Properties, TagTable, Value};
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

#[test]
fn short_filters_reuse_only_decisions_and_resume_at_dictionary_changes() {
    use ml_style_vm::{Feature, Properties, TagTable, Value};
    use std::sync::Arc;

    // More distinct pairs than the cache has slots. Repeat in reverse order
    // with varying paint inputs, then reuse the same indices in a new table.
    let mut batch = Vec::new();
    for reverse in [false, true] {
        let mut tags = Vec::new();
        for i in (0..2048).chain((0..2048).rev()) {
            let w = tags.len() as u32 / 12 % 7;
            tags.extend([0, 0, 1, i % 64, 2, i / 64, 1, u32::MAX, u32::MAX, 1, 3, w]);
        }
        let table = Arc::new(TagTable::new(
            vec!["a".into(), "a".into(), "b".into(), "w".into()],
            (0..64).map(|i| Value::Number(if reverse { 63. - i as f64 } else { i as f64 })).collect(),
            tags,
        ));
        for i in 0..4096 {
            batch.push(Feature::new(Properties::tags(table.clone(), 12 * i..12 * i + 12)));
        }
        batch.push(Feature::default());
    }

    let filters = [
        json!(["step", ["zoom"], ["<", ["get", "a"], 24], 11, ["==", ["get", "a"], 7]]),
        json!(["==", ["get", "b"], 23]),
        json!(["!", ["has", "a"]]),
        json!([">", ["get", "a"], 40]),
    ];
    for n in 1..=4 {
        let definitions: Vec<_> = filters[..n]
            .iter()
            .enumerate()
            .map(|(i, filter)| {
                json!({
                    "id":i.to_string(), "type":"line","source":"s","filter":filter,
                    "paint":{"line-width":["step",["zoom"],0,12,["number",["get","w"],9]]}
                })
            })
            .collect();
        let style = json!({"layers":definitions});
        let layers = StyleCompiler::new(&style).compile_filtered();
        assert!(layers.iter().all(|l| l.layer().filter().is_some()));
        let plan = LayerPlan::new(&layers, [Paint::LineWidth], 10.).unwrap();
        let mut scan = plan.scan(12.);
        for zoom in [10., 11.] {
            scan = scan.with_filter_zoom(zoom);
            let mut expected = Vec::new();
            for (i, f) in batch.iter().enumerate() {
                scan.evaluate(&EvalCtx::at_zoom(12.).with_feature(f), |l, v| expected.push((i, l, v[0].as_f64())));
            }
            let mut actual = Vec::new();
            scan.evaluate_many(&EvalCtx::at_zoom(12.), &batch, |i, l, v| actual.push((i, l, v[0].as_f64())));
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn single_filter_visits_hits_in_order_across_words_and_chunks() {
    use ml_style_vm::{Feature, Value};
    let style = json!({"layers":[{"id":"a","type":"line","filter":["==",["id"],1]}]});
    let layers = StyleCompiler::new(&style).compile_filtered();
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 0.).unwrap();
    let mut scan = plan.scan(0.);
    let mut features = vec![Feature::default(); 32779];
    for hits in [vec![], vec![0, 1, 7, 8, 15, 16, 32767, 32768, 32778], (0..features.len()).collect()] {
        for &i in &hits {
            features[i].id = Some(Value::Number(1.));
        }
        let mut actual = Vec::new();
        scan.evaluate_many(&EvalCtx::default(), &features, |i, _, _| actual.push(i));
        assert_eq!(actual, hits);
    }
}
