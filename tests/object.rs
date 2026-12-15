use ml_style_eval::{Object, Value};

#[test]
fn property_order_survives_replacement_removal_and_collection() {
    let mut props = Object::with_capacity(4);
    for key in ["b", "a", "d", "c"] {
        assert!(props.insert(key.into(), Value::Number(1.)).is_none());
    }
    assert_eq!(props.insert("b".into(), Value::Number(2.)).unwrap().as_f64(), Some(1.));
    assert!(props.remove("a").is_some());
    assert!(props.get("a").is_none());
    assert!(!props.contains_key("a"));
    props.insert("a".into(), Value::Null);
    *props.get_mut("d").unwrap() = Value::Bool(false);
    assert_eq!(props["b"].as_f64(), Some(2.));
    assert_eq!(props.values().len(), props.len());
    assert_eq!(props.iter().map(|(k, _)| k.as_ref()).collect::<Vec<_>>(), ["b", "d", "c", "a"]);
    let copy: Object = props.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    assert_eq!(Value::Object(copy.into()).to_js_string(), r#"{"b":2,"d":false,"c":1,"a":null}"#);
}

#[test]
fn collecting_duplicate_keys_keeps_first_position_and_last_value() {
    let props =
        Object::from_iter([("z".into(), Value::Null), ("a".into(), Value::Null), ("z".into(), Value::Bool(true))]);
    assert_eq!(Value::Object(props.into()).to_js_string(), r#"{"z":true,"a":null}"#);
}
