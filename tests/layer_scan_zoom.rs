use ml_style_eval::{
    EvalCtx,
    style::{LayerPlan, Paint, StyleCompiler},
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
    assert!(layers[0].layer().filter.is_some());
    let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
    let mut scan = plan.scan(11.);
    let feature = ml_style_eval::Feature::default();
    let mut ctx = EvalCtx::new(&feature);
    for (display, tile, expected) in
        [(11., 12., Some(4.)), (13., 11., None), (13., 12., Some(8.)), (11., 12., Some(4.))]
    {
        ctx.globals.zoom = display;
        let mut results = Vec::new();
        scan.evaluate_at_filter_zoom(&mut ctx, tile, |_, values| results.push(values[0].as_f64().unwrap()));
        assert_eq!(results, expected.as_slice());
        assert_eq!(ctx.globals.zoom, display);
        results.clear();
        scan.evaluate(&mut ctx, |_, values| results.push(values[0].as_f64().unwrap()));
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
    let doc = Document::parse(json!({"version":8,"layers":[
        {"id":"points","type":"circle","source":"points",
         "layout":{"circle-sort-key":["number",["get","rank"]]},
         "paint":{"circle-radius":["number",["get","radius"]]}}
    ]}));
    let layer = &doc.layers[0];
    let paint = Property::Paint(Paint::CircleRadius);
    let layout = Property::Layout(Layout::CircleSortKey);
    for selection in [vec![paint, layout], vec![paint, layout, paint]] {
        let plan = layer.prepare_properties(selection.clone()).unwrap();
        let mut scan = plan.scan(12.);
        for (radius, rank) in [(2., 7.), (4., 8.), (2., 7.)] {
            let table = Arc::new(TagTable {
                keys: vec!["radius".into(), "rank".into()],
                values: vec![Value::Number(radius), Value::Number(rank)],
                tags: vec![0, 0, 1, 1, 0, 1, 1, 0],
            });
            for (start, r, k) in [(0, radius, rank), (4, rank, radius), (0, radius, rank)] {
                let feature =
                    Feature { properties: Properties::Tags(table.clone(), start, start + 4), ..Default::default() };
                let mut ctx = EvalCtx::new(&feature);
                ctx.globals.zoom = 12.;
                let row = scan.evaluate(&mut ctx);
                assert_eq!(row.len(), selection.len());
                for (v, want) in row.iter().zip([r, k, r]) {
                    assert_eq!(v.as_f64(), Some(want));
                }
            }
        }
    }
}
