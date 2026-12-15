use ml_style_eval::{
    EvalCtx, Feature, FilterPlan, Globals, LineProgram, Properties, Value,
    style::{Document, Paint::*},
};
use serde_json::json;

#[test]
fn prepared_properties_and_filters_agree_with_fixed_zoom_batches() {
    let doc = Document::parse(json!({"version":8,"layers":[
        {"id":"roads","type":"line","filter":["step",["zoom"],false,12,["has","width"]],
         "paint":{
             "line-width":["interpolate",["linear"],["zoom"],10,1,16,["number",["get","width"]]],
             "line-color":["match",["get","class"],"primary","red","blue"],
             "line-gap-width":2,"line-offset":-1,"line-opacity":0.75,"line-blur":0.5
         }},
        {"id":"labels","type":"symbol","filter":["==",["get","class"],"primary"]}
    ]}));
    let layer = &doc.layers[0];
    let features = [json!({"class":"primary","width":7}), json!({"class":"path","width":4}), json!({})].map(|props| {
        let Value::Object(properties) = Value::from_json(&props) else { unreachable!() };
        Feature { properties: Properties::Object(properties), geom_type: Some("LineString"), ..Default::default() }
    });
    let filters = doc.layers.iter().map(|l| l.filter.clone().unwrap()).collect::<Vec<_>>();
    for zoom in [11.5, 12., 14.25, 16.] {
        let prepared = doc.prepare_zoom(zoom);
        let predicates = filters.iter().map(|f| prepared.expression(f)).collect::<Vec<_>>();
        let plan = FilterPlan::compile(&filters, zoom);
        let mut ctx = EvalCtx {
            globals: Globals { zoom, global_state: Some(doc.global_state.clone()), ..Default::default() },
            ..Default::default()
        };
        let mut rows = vec![false; features.len() * filters.len()];
        plan.evaluate_many(&ctx, &features, &mut rows);
        let keys = [LineOpacity, LineWidth, LineGapWidth, LineOffset, LineBlur];
        let numbers = keys.map(|key| prepared.property(layer.paint(key)));
        let color = prepared.property(layer.paint(LineColor));
        let program = LineProgram::build_at_zoom(layer, zoom).unwrap();
        let mut batch = program.batch(zoom);
        for (feature, row) in features.iter().zip(rows.chunks_exact(filters.len())) {
            ctx.feature = Some(feature);
            for ((filter, predicate), &actual) in filters.iter().zip(&predicates).zip(row) {
                let expected = filter.evaluate(&mut ctx).truthy();
                assert_eq!(predicate.evaluate(&mut ctx).truthy(), expected);
                assert_eq!(actual, expected);
            }
            let individual = |key| layer.paint(key).eval(zoom, Some(feature), None, &doc.global_state);
            let expected = keys.map(|key| individual(key).as_f64().unwrap().to_bits());
            assert_eq!(numbers.each_ref().map(|p| p.evaluate(&mut ctx).as_f64().unwrap().to_bits()), expected);
            let expected_color = individual(LineColor).to_json();
            assert_eq!(color.evaluate(&mut ctx).to_json(), expected_color);
            if let Some(v) = batch.eval(feature) {
                assert_eq!([v.opacity, v.width, v.gap, v.offset, v.blur].map(f64::to_bits), expected);
                assert_eq!(v.color.to_json(), expected_color);
            } else {
                assert!(feature.properties.get("width").is_none());
            }
        }
    }
}
