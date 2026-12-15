#[path = "../benches/support/mvt.rs"]
mod mvt;

use ml_style_eval::{EvalCtx, Feature, Properties, TagTable, Value, create_expression};
use serde_json::json;
use std::sync::Arc;

// A line with one tag and a point with no tags share the same dictionary.
const TILE: &[u8] = &[
    0x1a, 27, 0x0a, 1, b'r', 0x12, 8, 0x08, 7, 0x12, 2, 0, 0, 0x18, 2, 0x12, 2, 0x18, 1, 0x1a, 1, b'k', 0x22, 3, 0x0a,
    1, b'v', 0x78, 2,
];

#[test]
fn mvt_benchmark_keeps_ids_types_and_per_feature_tag_ranges() {
    let input = mvt::Input::decode(TILE, "source".into(), 14.);
    assert_eq!(input.source, "source");
    assert_eq!(input.zoom, 14.);
    let rows = &input.layers["r"];
    assert_eq!(rows[0].id.as_ref().and_then(Value::as_f64), Some(7.));
    assert_eq!(rows[0].geom_type, Some("LineString"));
    assert_eq!(rows[1].geom_type, Some("Point"));
    assert!(rows[1].id.is_none());
    let (Properties::Tags(a, 0, 2), Properties::Tags(b, 2, 2)) = (&rows[0].properties, &rows[1].properties) else {
        panic!("lost tag ranges")
    };
    assert!(Arc::ptr_eq(a, b));
    assert!(a.values[0].strict_eq(&Value::str("v")));
}

#[test]
fn invalid_tag_ranges_behave_like_empty_properties() {
    let table = Arc::new(TagTable { keys: vec!["k".into()], values: vec![Value::Number(7.)], tags: vec![0, 0] });
    let expr = create_expression(&json!(["number", ["get", "k"], 42]), &json!({"type":"number"}), None).unwrap();
    for (start, end) in [(2, 1), (0, 3), (3, 3), (0, u32::MAX), (2, 2)] {
        let properties = Properties::Tags(table.clone(), start, end);
        assert!(properties.get("k").is_none());
        assert!(!properties.contains_key("k"));
        assert!(properties.to_object().is_empty());
        let feature = Feature { properties, ..Default::default() };
        let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
        assert_eq!(expr.evaluate_without_error_handling(&mut ctx).unwrap().as_f64(), Some(42.));
    }
}

#[test]
fn tag_lookup_and_object_use_the_last_complete_valid_pair() {
    let table = Arc::new(TagTable {
        keys: vec!["k".into(), "k".into()],
        values: vec![Value::Number(1.), Value::Number(2.)],
        tags: vec![0, 0, 1, 1, 0, 9, 8, 0, 0],
    });
    let properties = Properties::Tags(table, 0, 9);
    assert_eq!(properties.get("k").and_then(Value::as_f64), Some(2.));
    let object = properties.to_object();
    assert_eq!(object.len(), 1);
    assert_eq!(object["k"].as_f64(), Some(2.));
}

#[test]
#[should_panic(expected = "Invalid MVT tags")]
fn mvt_benchmark_rejects_out_of_range_keys() {
    let mut invalid = TILE.to_vec();
    invalid[11] = 1;
    mvt::Input::decode(&invalid, "source".into(), 14.);
}
