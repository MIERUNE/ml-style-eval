use ml_style_eval::{EvalCtx, Feature, Globals, Object, PropValue, Properties, TagTable, Value, style::*};
use serde_json::{Value as J, json};
use std::sync::Arc;

fn style() -> J {
    json!({"version":8,"sources":{"s":{"type":"geojson","data":{"type":"FeatureCollection","features":[]}}},
        "state":{"k":{"default":3}},"layers":[
        {"id":"roads","type":"line","source":"s","filter":["==",["get","class"],"road"],
            "paint":{"line-width":["number",["get","w"],1],"line-offset":["number",["global-state","k"],2],
            "line-opacity":["match",["get","class"],"road",0.5,0.8]}},
        {"id":"outline","ref":"roads","paint":{"line-width":["number",["get","w"],1]}},
        {"id":"paths","type":"line","source":"s","filter":["==",["get","class"],"path"],
            "paint":{"line-width":["number",["get","w"],1]}}
    ]})
}

fn same(a: &PropValue, b: &PropValue) -> bool {
    matches!((a,b),(PropValue::Expr(x),PropValue::Expr(y)) if Arc::ptr_eq(x,y))
}
#[test]
fn incremental_edits_retain_only_valid_programs() {
    let mut c = IncrementalCompiler::default();
    let mut j = style();
    let (a, issues) = c.update(j.clone());
    assert_eq!(issues, validate(&j));
    assert_eq!(c.reused_expressions(), 0);
    let n = c.cached_expressions();
    let (b, _) = c.update(j.clone());
    assert_eq!(n, c.reused_expressions());
    let width = Paint::LineWidth;
    let offset = Paint::LineOffset;
    assert!(same(a.layers[0].paint(width), b.layers[1].paint(width)));
    j["state"]["k"]["default"] = json!(8);
    let (updated, _) = c.update(j.clone());
    assert_eq!(c.reused_expressions(), n - 1);
    assert!(same(a.layers[0].paint(width), updated.layers[0].paint(width)));
    for (doc, v) in [(&a, 3.), (&updated, 8.)] {
        assert_eq!(doc.layers[0].paint(offset).evaluate(&mut EvalCtx::default()).as_f64(), Some(v));
    }
    j["layers"][0]["filter"] = json!(["==", ["get", "class"], "trail"]);
    j["layers"][2]["paint"]["line-width"] = json!(["number", ["get", "width"], 2]);
    j["layers"].as_array_mut().unwrap().swap(0, 2);
    let (edited, issues) = c.update(j.clone());
    assert_eq!(issues, validate(&j));
    assert_eq!(edited.layers[1].same_layout, 1);
    assert_eq!(edited.layers[2].same_layout, 1);
    assert!(Arc::ptr_eq(edited.layers[1].filter.as_ref().unwrap(), edited.layers[2].filter.as_ref().unwrap()));
    assert!(!same(edited.layers[0].paint(width), a.layers[2].paint(width)));
    j["layers"][2]["filter"] = json!(["=="]);
    let (invalid, issues) = c.update(j.clone());
    assert_eq!(issues, validate(&j));
    assert!(invalid.layers[1].filter.is_none());
    j["layers"] = json!([]);
    c.update(j);
    assert_eq!(c.cached_expressions(), 0);
}

#[test]
fn batch_agrees_with_individual_values_across_tiles_and_zooms() {
    let doc = Document::parse(json!({"layers":[{"type":"line","paint":{
        "line-width":["interpolate",["linear"],["zoom"],0,0,10,["number",["get","w"],1]],
        "line-opacity":["case",["boolean",["feature-state","selected"],false],0.8,0.1],
        "line-color":["interpolate",["linear"],["zoom"],0,"red",10,"blue"]
    }}]}));
    let l = &doc.layers[0];
    let keys = [Paint::LineWidth, Paint::LineOpacity, Paint::LineColor, Paint::LineWidth];
    let plan = l.prepare_properties(keys).unwrap();
    assert!(l.prepare_properties([Paint::FillColor]).is_none());
    let mut scan = plan.scan(5.);
    let table = |n| {
        Arc::new(TagTable {
            keys: vec!["w".into()],
            values: vec![Value::Number(n), Value::Number(4.)],
            tags: vec![0, 0, 0, 1, 0, 9],
        })
    };
    let a = table(2.);
    let b = table(6.);
    for t in [&a, &a, &b, &a] {
        for (z, end) in [(5., 2), (5., 4), (5., 6), (8., 2), (5., 2), (f64::NAN, 2), (5., 0)] {
            let f = Feature::new(Properties::Tags(t.clone(), 0, end));
            for flag in [true, false] {
                let state = Object::from_iter([("selected".into(), Value::Bool(flag))]);
                let mut ctx = EvalCtx::new(&f);
                ctx.feature_state = Some(&state);
                ctx.globals = Globals::at_zoom(z);
                let expected = keys.map(|k| l.paint(k).evaluate(&mut ctx).to_json());
                let actual = scan.evaluate(&mut ctx).iter().map(Value::to_json).collect::<Vec<_>>();
                assert_eq!(expected.as_slice(), actual);
            }
        }
    }
}

#[test]
fn filtered_group_matches_individual_layers_in_order() {
    let style = style();
    let layers = StyleCompiler::new(&style).compile_filtered();
    let keys = [Paint::LineWidth, Paint::LineOpacity];
    let plan = LayerPlan::new(&layers, keys, 10.).unwrap();
    let mut scan = plan.scan(10.);
    for name in ["road", "path", "other", "road"] {
        let f = Feature::new(Properties::Object(Arc::new(Object::from_iter([
            ("class".into(), Value::str(name)),
            ("w".into(), Value::Number(7.)),
        ]))));
        let mut ctx = EvalCtx::new(&f);
        for z in [10., 11., f64::NAN] {
            ctx.globals.zoom = z;
            let mut actual = Vec::new();
            scan.evaluate(&mut ctx, |l, row| {
                actual.push((l.id.clone(), row.iter().map(Value::to_json).collect::<Vec<_>>()))
            });
            let expected = layers
                .iter()
                .map(FilteredLayer::layer)
                .filter_map(|l| {
                    if !l.filter.as_ref()?.evaluate(&mut ctx).truthy() {
                        return None;
                    }
                    Some((l.id.clone(), keys.map(|k| l.paint(k).evaluate(&mut ctx).to_json()).to_vec()))
                })
                .collect::<Vec<_>>();
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn mixed_outputs_follow_image_changes() {
    let d = Document::parse(json!({"layers":[{"type":"symbol","layout":{
        "icon-image":["coalesce",["image","a"],["image","b"]]
    }}]}));
    let plan = d.layers[0]
        .prepare_properties([Property::Layout(Layout::IconImage), Property::Paint(Paint::IconOpacity)])
        .unwrap();
    let mut scan = plan.scan(2.);
    for name in ["a", "b", "a"] {
        let lookup = |s: &str| s == name;
        let mut ctx = EvalCtx { globals: Globals::at_zoom(2.), image_lookup: Some(&lookup), ..Default::default() };
        let row = scan.evaluate(&mut ctx);
        assert!(matches!(&row[0],Value::ResolvedImage(image) if image.available && image.name==name));
        assert_eq!(row[1].as_f64(), Some(1.));
    }
}

#[test]
fn errors_can_be_propagated() {
    fn compile() -> Result<(), Box<dyn std::error::Error>> {
        ml_style_eval::compile_filter(&json!(["=="]), None)?;
        Ok(())
    }
    assert!(!compile().unwrap_err().to_string().is_empty());
}

#[test]
fn update_distinguishes_signed_zero_and_reordered_literals() {
    let mut compiler = IncrementalCompiler::default();
    let mut j = style();
    j["layers"][0]["paint"]["line-offset"] = json!(["literal", 0.0]);
    j["layers"][0]["paint"]["line-width"] = json!(["number", ["get", "w"], 1]);
    let (a, _) = compiler.update(j.clone());
    j["layers"][0]["paint"]["line-offset"] = json!(["literal", -0.0]);
    let (b, _) = compiler.update(j);
    for (d, n) in [(&a, 0.0_f64), (&b, -0.0_f64)] {
        let plan = LayerPlan::from_layers(&d.layers, [Paint::LineOffset], 10.).unwrap();
        let f = Feature::new(Properties::Object(Arc::new(Object::from_iter([("class".into(), Value::str("road"))]))));
        let mut ctx = EvalCtx::new(&f);
        ctx.globals.zoom = 10.;
        let mut values = vec![];
        plan.scan(10.).evaluate(&mut ctx, |_, row| values.push(row[0].as_f64().unwrap().to_bits()));
        assert_eq!(values, [n.to_bits(), 0f64.to_bits()]);
    }
    let mut j = json!({"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{
        "background-opacity":["case",["==",["to-string",["literal",{"a":1,"b":2}]],"{\"a\":1,\"b\":2}"],1,0]
    }}]});
    for (obj, n) in [(json!({"a":1,"b":2}), 1.), (json!({"b":2,"a":1}), 0.)] {
        j["layers"][0]["paint"]["background-opacity"][1][1][1][1] = obj;
        let (d, issues) = compiler.update(j.clone());
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(d.layers[0].paint(Paint::BackgroundOpacity).evaluate(&mut EvalCtx::default()).as_f64(), Some(n));
    }
}
