use ml_style_eval::GeometryType;
use ml_style_eval::{CanonicalTileId, EvalCtx, Expression, Feature, Properties, TagTable, Value, compile_expression};
use serde_json::json;
use std::sync::Arc;

fn tables() -> Vec<Arc<TagTable>> {
    let classes = ["road", "rail", "water", "park", "other"];
    (0..6)
        .map(|t| {
            // Each tile orders its keys and values differently, so a stale binding would misread them.
            let mut keys: Vec<Arc<str>> = vec!["class".into(), "rank".into(), "name".into()];
            keys.rotate_left(t % 3);
            let mut values: Vec<Value> = classes.iter().map(|c| Value::from_json(&json!(c))).collect();
            values.extend((0..5).map(|r| Value::from_json(&json!(r * 10 + t))));
            values.rotate_left(t % 7);
            let pos = |v: &Value| values.iter().position(|w| w.to_json() == v.to_json()).unwrap() as u32;
            let key = |k: &str| keys.iter().position(|w| &**w == k).unwrap() as u32;
            let mut tags = Vec::new();
            for f in 0..40 {
                tags.extend([key("class"), pos(&Value::from_json(&json!(classes[(f + t) % 5])))]);
                tags.extend([key("rank"), pos(&Value::from_json(&json!((f % 5) * 10 + t)))]);
            }
            Arc::new(TagTable::new(keys, values, tags))
        })
        .collect()
}

fn expressions() -> Vec<Expression> {
    let spec = json!({"type": "number", "default": -1});
    let polygon =
        json!({"type": "Polygon", "coordinates": [[[-170, -80], [170, -80], [170, 80], [-170, 80], [-170, -80]]]});
    [
        json!(["match", ["get", "class"], "road", 1, "rail", 2, "water", 3, 0]),
        json!(["*", ["number", ["get", "rank"]], ["case", ["==", ["get", "class"], "park"], 2, 3]]),
        json!(["case", ["within", polygon], ["number", ["get", "rank"]], -5]),
    ]
    .iter()
    .map(|e| compile_expression(e, &spec, None).unwrap())
    .collect()
}

fn run(exprs: &[Expression], tables: &[Arc<TagTable>], order: &[usize]) -> Vec<String> {
    let mut scans: Vec<_> = exprs.iter().map(Expression::scan).collect();
    let mut out = Vec::new();
    for &t in order {
        let table = &tables[t];
        for f in 0..40u32 {
            let mut feature = Feature::new(Properties::tags(table.clone(), f * 4..f * 4 + 4));
            feature.geometry_type = Some(GeometryType::Point);
            feature = feature.with_geometry(vec![vec![[(f * 200) as f64, (t * 1000) as f64]]]);

            for (i, e) in exprs.iter().enumerate() {
                let mut ctx = EvalCtx::at_zoom((t % 3) as f64).with_feature(&feature);
                ctx.canonical = Some(CanonicalTileId { z: (t % 3) as u8, x: 0, y: 0 });

                let result = e.evaluate(&ctx);
                assert_eq!(scans[i].evaluate(&ctx).as_f64(), result.as_f64());
                out.push(format!("{t}/{f}/{i}={}", result.to_json()));
            }
        }
    }
    out
}

#[test]
fn shared_expressions_match_sequential_results() {
    let (exprs, tables) = (Arc::new(expressions()), Arc::new(tables()));
    let order: Vec<usize> = (0..300).map(|i| (i * 7) % tables.len()).collect();
    let expected = run(&exprs, &tables, &order);
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let (exprs, tables) = (exprs.clone(), tables.clone());
            let mut order = order.clone();
            order.rotate_left(n * 37);
            std::thread::spawn(move || (order.clone(), run(&exprs, &tables, &order)))
        })
        .collect();
    for t in threads {
        let (order, got) = t.join().unwrap();
        assert_eq!(got, run(&expressions(), &tables, &order));
    }
    assert!(!expected.is_empty());
}
#[test]
fn traits() {
    use ml_style_eval::{
        GlobalState, NumberEvaluator, ParseErrors, PreparedExpression, PropValue,
        plan::{FilterBatch, FilterPlan, LayerPlan, LineProgram, PropertyPlan},
        source::Source,
        style::{Document, IncrementalCompiler, Layer, PreparedDocument, PreparedProperty, StyleCompiler},
    };
    fn share<T: Send + Sync>() {}
    share::<Document>();
    share::<PreparedDocument>();
    share::<PreparedExpression>();
    share::<PreparedProperty>();
    share::<IncrementalCompiler>();
    share::<Expression>();
    share::<Layer>();
    share::<StyleCompiler>();
    share::<FilterPlan>();
    share::<FilterBatch>();
    share::<LineProgram>();
    share::<Feature>();
    share::<Value>();
    share::<GlobalState>();
    share::<LayerPlan>();
    share::<PropertyPlan>();
    share::<Source>();
    share::<ParseErrors>();
    share::<NumberEvaluator>();
    share::<PropValue>();
}

#[test]
fn workers_scan_shared_prepared_widths_across_tiles_and_zooms() {
    use ml_style_eval::style::{Document, Paint};
    let width = json!([
        "interpolate",
        ["linear"],
        ["zoom"],
        10,
        ["number", ["get", "rank"]],
        18,
        ["match", ["get", "class"], "road", 6, "rail", 4, 2]
    ]);
    let doc = Document::parse_lenient(json!({"version":8,"layers":[
        {"id":"a","type":"line","paint":{"line-width":width}},
        {"id":"b","type":"line","paint":{"line-width":width}}
    ]}));
    let prepared = doc.prepare_zoom(14.);
    let properties = [0, 1].map(|i| prepared.property(doc.layers()[i].paint(Paint::LineWidth)));
    let widths = [0, 1].map(|i| {
        let e = doc.layers()[i].paint(Paint::LineWidth).as_expression().unwrap();
        prepared.expression(e)
    });
    let tiles = tables();
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let width = &widths[worker % 2];
            let property = &properties[worker % 2];
            let (tiles, barrier) = (&tiles, &barrier);
            scope.spawn(move || {
                let mut scan = width.scan();
                let mut property_scan = property.scan();
                barrier.wait();
                for i in 0..tiles.len() {
                    let t = (worker + i) % tiles.len();
                    for row in 0..40 {
                        let start = row * 4;
                        let f = Feature::new(Properties::tags(tiles[t].clone(), start..start + 4));
                        let mut ctx = EvalCtx::default().with_feature(&f);
                        let low = f64::from(row % 5 * 10) + t as f64;
                        let high = match (row as usize + t) % 5 {
                            0 => 6.,
                            1 => 4.,
                            _ => 2.,
                        };
                        for (zoom, expected) in [(14., (low + high) / 2.), (10., low), (18., high)] {
                            ctx.globals.zoom = zoom;
                            assert_eq!(scan.evaluate(&ctx).as_f64(), Some(expected));
                            assert_eq!(property_scan.evaluate(&ctx).as_f64(), Some(expected));
                        }
                    }
                }
                let mut ctx = EvalCtx::default();
                ctx.globals.zoom = 14.;
                assert!(scan.try_evaluate(&ctx).is_err());
                assert_eq!(scan.evaluate(&ctx).as_f64(), Some(1.));
            });
        }
    });
}
