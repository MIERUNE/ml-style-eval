use ml_style_eval::{
    EvalCtx, Expression, Feature, Object, Properties, RuntimeError, Value, compile_filter, create_expression,
};
use serde_json::{Value as Json, json};

fn evaluate(expr: &Expression, value: Value) -> Result<Value, RuntimeError> {
    let mut props = Object::default();
    props.insert("v".into(), value.clone());
    let feature = Feature {
        id: Some(value),
        properties: Properties::Object(props.into()),
        geom_type: Some("LineString"),
        ..Feature::default()
    };
    expr.evaluate_without_error_handling(&mut EvalCtx { feature: Some(&feature), ..EvalCtx::default() })
}

fn legacy(key: &str, values: &[Json]) -> Expression {
    let mut filter = vec![json!("in"), json!(key)];
    filter.extend_from_slice(values);
    compile_filter(&Json::Array(filter), None).unwrap()
}

#[test]
fn membership_is_strict_on_both_sides_of_the_cutoffs() {
    for len in [64, 65, 200, 201] {
        let values: Vec<_> = (0..len).rev().map(|i| json!(i)).collect();
        let modern = compile_filter(&json!(["in", ["get", "v"], ["literal", values]]), None).unwrap();
        for expr in [modern, legacy("v", &values), legacy("$id", &values)] {
            for (needle, hit) in [
                (Value::Number(-0.), true),
                (Value::Number((len - 1) as f64), true),
                (Value::Number(len as f64), false),
                (Value::Number(f64::NAN), false),
                (Value::str("0"), false),
                (Value::Bool(false), false),
            ] {
                assert_eq!(evaluate(&expr, needle).unwrap().truthy(), hit);
            }
            assert!(!expr.evaluate_without_error_handling(&mut EvalCtx::default()).unwrap().truthy());
        }
    }
}

#[test]
fn strings_and_non_scalar_needles_keep_filter_semantics() {
    let mut values = vec![json!("Point"); 100];
    values.push(json!("LineString"));
    let modern = compile_filter(&json!(["in", ["get", "v"], ["literal", values]]), None).unwrap();
    let object = Value::from_json(&json!({}));
    assert!(evaluate(&modern, object.clone()).unwrap_err().message.contains("first argument"));
    assert!(!evaluate(&legacy("v", &values), object).unwrap().truthy());
    assert!(evaluate(&legacy("$type", &values), Value::Null).unwrap().truthy());
    assert!(!legacy("$type", &values).evaluate(&mut EvalCtx::default()).truthy());
    for expr in [modern, legacy("v", &values), legacy("$id", &values)] {
        assert!(evaluate(&expr, Value::str("LineString")).unwrap().truthy());
        assert!(!evaluate(&expr, Value::str("linestring")).unwrap().truthy());
    }
    values.push(json!(42));
    let mixed = compile_filter(&json!(["in", ["get", "v"], ["literal", values]]), None).unwrap();
    assert!(evaluate(&mixed, Value::Number(42.)).unwrap().truthy());
    assert!(evaluate(&mixed, Value::str("Point")).unwrap().truthy());
}

#[test]
fn index_of_respects_duplicates_and_start_offsets() {
    let mut values = vec![json!("other"); 101];
    values[3] = json!("match");
    values[99] = json!("match");
    for (from, expected) in [(None, 3.), (Some(4), 99.), (Some(-2), 99.), (Some(100), -1.)] {
        let mut input = json!(["index-of", ["get", "v"], ["literal", values]]);
        if let Some(start) = from {
            input.as_array_mut().unwrap().push(json!(start));
        }
        let expr = create_expression(&input, &Json::Null, None).unwrap();
        assert_eq!(evaluate(&expr, Value::str("match")).unwrap().as_f64(), Some(expected));
        assert_eq!(evaluate(&expr, Value::str("absent")).unwrap().as_f64(), Some(-1.));
        assert!(evaluate(&expr, Value::from_json(&json!([]))).is_err());
    }
}

#[test]
fn numeric_positions_at_the_index_boundary() {
    for len in [23, 24, 64, 65] {
        let mut values: Vec<_> = (0..len).map(|v| json!(v)).collect();
        values[len - 1] = json!(0);
        let input = json!(["index-of", ["get", "v"], ["literal", values]]);
        let expr = create_expression(&input, &Json::Null, None).unwrap();
        for (needle, expected) in [
            (Value::Number(-0.), 0.),
            (Value::Number((len - 2) as f64), (len - 2) as f64),
            (Value::Number(f64::NAN), -1.),
            (Value::str("0"), -1.),
        ] {
            assert_eq!(evaluate(&expr, needle).unwrap().as_f64(), Some(expected));
        }
    }
}
