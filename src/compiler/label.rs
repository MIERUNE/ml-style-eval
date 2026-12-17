//! Single-section labels built from feature properties. Keep the tree for
//! multi-section labels, arbitrary dynamic keys and inputs with special coercion rules.
use super::{Expr, Node, Type, Value};
use crate::{MAX_BUILT_STRING, Properties, PropertyRef};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::string::ToString;
use alloc::sync::Arc;
use alloc::vec::Vec;

#[derive(Debug)]
pub(crate) struct Label {
    branches: Vec<(Arc<str>, Text)>,
    otherwise: Text,
}

#[derive(Debug)]
enum Text {
    Property(Arc<str>),
    StringProperty(Arc<str>),
    First(Vec<Arc<str>>),
    Conditional(Box<ConditionalKeys>),
    Concat(Vec<Part>),
}

/// Two ordered property lists selected by one shared string comparison.
#[derive(Debug)]
struct ConditionalKeys {
    key: Arc<str>,
    expected: Arc<str>,
    yes: Vec<Arc<str>>,
    no: Vec<Arc<str>>,
}

fn literal_string(e: &Expr) -> Option<&Arc<str>> {
    let Node::Literal(Value::String(s)) = &e.node else { return None };
    Some(s)
}

fn equality(e: &Expr) -> Option<(Arc<str>, Arc<str>)> {
    let Node::Comparison { op: super::CmpOp::Eq, lhs, rhs, collator: None, .. } = &e.node else { return None };
    Some((property(lhs, "get")?, literal_string(rhs)?.clone()))
}

impl ConditionalKeys {
    fn compile(args: &[Expr]) -> Option<Self> {
        let [first, rest @ ..] = args else { return None };
        let input = property_key(first, "get")?;
        let Node::Case { branches, otherwise } = &input.node else { return None };
        let [(test, value)] = branches.as_slice() else { return None };
        let (key, expected) = equality(test)?;
        let mut yes = vec![literal_string(value)?.clone()];
        let mut no = vec![literal_string(otherwise)?.clone()];
        for (i, fallback) in rest.iter().enumerate() {
            if let Node::Case { branches, otherwise } = &fallback.node {
                let [(test, value)] = branches.as_slice() else { return None };
                let (k, v) = equality(test)?;
                if k != key || v != expected {
                    return None;
                }
                let last = i + 1 == rest.len();
                append_keys(value, last, &mut yes)?;
                append_keys(otherwise, last, &mut no)?;
            } else {
                let k = property(fallback, "get")?;
                yes.push(k.clone());
                no.push(k);
            }
        }
        Some(Self { key, expected, yes, no })
    }
}

// Formatting a missing value yields an empty label, which stops coalesce.
// Only a terminal conversion can be moved after the property lookups.
fn append_keys(mut e: &Expr, last: bool, keys: &mut Vec<Arc<str>>) -> Option<()> {
    if last
        && e.ty == Type::Formatted
        && let Node::Coercion { args, .. } = &e.node
    {
        let [input] = args.as_slice() else { return None };
        e = input;
    }
    if let Node::Coalesce(args) = &e.node {
        for arg in args {
            keys.push(property(arg, "get")?);
        }
    } else {
        keys.push(property(e, "get")?);
    }
    Some(())
}

#[derive(Debug)]
enum Part {
    Property(Arc<str>),
    // Reuse the value fetched by the branch's successful `has` test.
    Tested,
    Literal(Arc<str>),
}

impl Part {
    fn borrowed_text<'a>(&'a self, props: &'a Properties, tested: Option<PropertyRef<'a>>) -> Option<&'a str> {
        let value = match self {
            Self::Literal(text) => return Some(text),
            Self::Property(key) => props.get(key),
            Self::Tested => tested,
        };
        match value {
            None | Some(PropertyRef::Null) => Some(""),
            Some(value) => value.as_str(),
        }
    }
}

fn property_key<'a>(e: &'a Expr, op: &str) -> Option<&'a Expr> {
    let Node::Compound { name, args, .. } = &e.node else { return None };
    let [key] = args.as_ref() else { return None };
    (*name == op).then_some(key)
}

fn property(e: &Expr, op: &str) -> Option<Arc<str>> {
    literal_string(property_key(e, op)?).cloned()
}

impl Label {
    pub(crate) fn build(e: &Expr) -> Option<Arc<Self>> {
        if e.ty != Type::Formatted || super::mode() == 0 {
            return None;
        }
        let mut branches = Vec::new();
        let otherwise = match &e.node {
            Node::Case { branches: tests, otherwise } => {
                for (test, output) in tests {
                    let key = property(test, "has")?;
                    let text = Text::compile(output, Some(&key))?;
                    branches.push((key, text));
                }
                Text::compile(otherwise, None)?
            }
            _ => Text::compile(e, None)?,
        };
        super::count(1);
        Some(Arc::new(Self { branches, otherwise }))
    }

    pub(super) fn evaluate(&self, props: &Properties) -> Option<String> {
        let (output, tested) = self
            .branches
            .iter()
            .find_map(|(key, text)| props.get(key).map(|value| (text, Some(value))))
            .unwrap_or((&self.otherwise, None));
        match output {
            Text::Property(key) => Some(props.get(key).map_or_else(String::new, PropertyRef::to_js_string)),
            Text::StringProperty(key) => {
                // Explicit to-string limits generated text, but passes existing strings through.
                let value = props.get(key).unwrap_or(PropertyRef::Null);
                if let PropertyRef::String(s) = value {
                    return Some(s.to_string());
                }
                let mut text = String::new();
                value.try_append_text(&mut text, MAX_BUILT_STRING)?;
                Some(text)
            }
            Text::First(keys) => first_text(props, keys),
            Text::Conditional(plan) => {
                let matches = props.get(&plan.key).and_then(PropertyRef::as_str) == Some(&plan.expected);
                first_text(props, if matches { &plan.yes } else { &plan.no })
            }
            Text::Concat(parts) => {
                if let [left, Part::Literal(separator), right] = parts.as_slice()
                    && let Some(left) = left.borrowed_text(props, tested)
                    && let Some(right) = right.borrowed_text(props, tested)
                {
                    let len = left.len().saturating_add(separator.len()).saturating_add(right.len());
                    if len > MAX_BUILT_STRING {
                        return None;
                    }
                    let mut out = String::with_capacity(len);
                    out.push_str(left);
                    out.push_str(separator);
                    out.push_str(right);
                    return Some(out);
                }
                let mut out = String::with_capacity(32);
                for part in parts {
                    match part {
                        Part::Tested => tested?.try_append_text(&mut out, MAX_BUILT_STRING)?,
                        Part::Literal(s) => {
                            if s.len() > MAX_BUILT_STRING - out.len() {
                                return None;
                            }
                            out.push_str(s);
                        }
                        Part::Property(key) => {
                            if let Some(value) = props.get(key) {
                                value.try_append_text(&mut out, MAX_BUILT_STRING)?;
                            }
                        }
                    }
                }
                Some(out)
            }
        }
    }
}

fn first_text(props: &Properties, keys: &[Arc<str>]) -> Option<String> {
    for key in keys {
        match props.get(key) {
            None | Some(PropertyRef::Null) => continue,
            // coalesce tracks unavailable images and their fallback names.
            Some(PropertyRef::Other(Value::ResolvedImage(_))) => return None,
            Some(v) => return Some(v.to_js_string()),
        }
    }
    Some(String::new())
}

impl Text {
    fn compile(e: &Expr, tested: Option<&Arc<str>>) -> Option<Self> {
        // Require the implicit formatted coercion. A raw get or coalesce
        // could have a different return type or preserve a value's identity.
        let Node::Coercion { args, .. } = &e.node else { return None };
        let [input] = args.as_slice() else { return None };
        if e.ty != Type::Formatted {
            return None;
        }
        match &input.node {
            Node::Coercion { args, .. } if input.ty == Type::String => {
                let [arg] = args.as_slice() else { return None };
                property(arg, "get").map(Self::StringProperty)
            }
            Node::Coalesce(args) => {
                if let Some(plan) = ConditionalKeys::compile(args) {
                    return Some(Self::Conditional(Box::new(plan)));
                }
                Some(Self::First(args.iter().map(|e| property(e, "get")).collect::<Option<_>>()?))
            }
            Node::Compound { name, args, .. } if *name == "concat" => {
                let parts = args
                    .iter()
                    .map(|arg| match &arg.node {
                        Node::Literal(Value::String(s)) => Some(Part::Literal(s.clone())),
                        _ => property(arg, "get")
                            .map(|k| if Some(&k) == tested { Part::Tested } else { Part::Property(k) }),
                    })
                    .collect::<Option<_>>()?;
                Some(Self::Concat(parts))
            }
            _ => property(input, "get").map(Self::Property),
        }
    }
}

#[cfg(any(test, feature = "internal-verify-vm"))]
pub(super) fn verify(text: &str, reference: Value) {
    let Value::Formatted(label) = reference else { panic!("expected a formatted label") };
    let [part] = label.sections.as_slice() else { panic!("expected one section") };
    assert_eq!(part.text, text);
    assert!(
        part.image.is_none()
            && part.scale.is_none()
            && part.font_stack.is_none()
            && part.text_color.is_none()
            && part.vertical_align.is_none()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EvalContext, Feature, Properties, compile_expression};
    use serde_json::{Value as Json, json};

    fn compile(input: Json) -> crate::Expression {
        compile_expression(&input, &json!({"type":"formatted"}), None).unwrap()
    }

    fn feature(data: Json) -> Feature {
        let Value::Object(values) = Value::from_json(&data) else { unreachable!() };
        Feature { properties: Properties::Object(values), ..Feature::default() }
    }

    #[test]
    fn labels_preserve_presence_nulls_and_scalar_conversion() {
        let e = compile(json!([
            "case",
            ["has", "local"],
            ["concat", ["get", "latin"], " ／ ", ["get", "local"]],
            ["has", "short"],
            ["get", "short"],
            ["coalesce", ["get", "en"], ["get", "name"]]
        ]));
        let program = e.label.as_ref().unwrap();
        for (data, expected) in [
            (json!({"latin":"Tokyo","local":"東京"}), "Tokyo ／ 東京"),
            (json!({"local":null,"short":"ignored"}), " ／ "),
            (json!({"short":false}), "false"),
            (json!({"en":null,"name":"Львів"}), "Львів"),
            (json!({"en":0,"name":"unused"}), "0"),
            (json!({"en":"","name":"unused"}), ""),
            (json!({}), ""),
        ] {
            let f = feature(data);
            let ctx = EvalContext { feature: Some(&f), ..Default::default() };
            assert_eq!(program.evaluate(&f.properties).as_deref(), Some(expected));
            verify(expected, e.eval_tree(&ctx).unwrap());
            verify(expected, e.try_evaluate(&ctx).unwrap());
        }
    }

    #[test]
    fn explicit_string_labels_match_tree_for_objects_and_tags() {
        let e = compile(json!(["to-string", ["get", "ref"]]));
        let plan = e.label.as_ref().unwrap();
        for data in [
            json!({}),
            json!({"ref":null}),
            json!({"ref":false}),
            json!({"ref":-0.0}),
            json!({"ref":12.5}),
            json!({"ref":"東京"}),
            json!({"ref":["a", 1]}),
            json!({"ref":{"name":"山"}}),
            json!({"ref":"x".repeat(MAX_BUILT_STRING + 1)}),
            // JSON brackets and quotes add four bytes.
            json!({"ref":["x".repeat(MAX_BUILT_STRING - 4)]}),
        ] {
            for f in [feature(data.clone()), crate::compiler::checks::feature(data)] {
                let ctx = EvalContext::new(&f);
                let text = plan.evaluate(&f.properties).unwrap();
                verify(&text, e.eval_tree(&ctx).unwrap());
                verify(&text, e.try_evaluate(&ctx).unwrap());
            }
        }
    }

    #[test]
    fn oversized_string_labels_fall_back_for_the_original_error() {
        let e = compile(json!(["to-string", ["get", "ref"]]));
        let data = json!({"ref":["x".repeat(MAX_BUILT_STRING - 3)]});
        for f in [feature(data.clone()), crate::compiler::checks::feature(data)] {
            let ctx = EvalContext::new(&f);
            assert!(e.label.as_ref().unwrap().evaluate(&f.properties).is_none());
            assert_eq!(e.try_evaluate(&ctx).unwrap_err(), e.eval_tree(&ctx).unwrap_err());
        }
    }

    #[test]
    fn conditional_keys_select_ordered_fallbacks() {
        let test = json!(["==", ["get", "kind"], "park"]);
        let e = compile(json!([
            "coalesce",
            ["get", ["case", test, "title", "short"]],
            ["case", test, ["get", "alt"], ["coalesce", ["get", "title"], ["get", "alt"]]]
        ]));
        let plan = e.label.as_ref().unwrap();
        for (data, expected) in [
            (json!({"kind":"park","title":"A","short":"B"}), "A"),
            (json!({"kind":"park","title":null,"short":"B","alt":"C"}), "C"),
            (json!({"kind":"other","short":false,"title":"A"}), "false"),
            (json!({"kind":1,"title":0,"alt":"C"}), "0"),
            (json!({"short":"","title":"A"}), ""),
            (json!({"short":null,"alt":"C"}), "C"),
            (json!({}), ""),
        ] {
            for f in [feature(data.clone()), crate::compiler::checks::feature(data)] {
                let ctx = EvalContext { feature: Some(&f), ..Default::default() };
                assert_eq!(plan.evaluate(&f.properties).as_deref(), Some(expected));
                verify(expected, e.eval_tree(&ctx).unwrap());
            }
        }
    }

    #[test]
    fn conditional_keys_reject_unrelated_tests_and_nonterminal_formatting() {
        let test = json!(["==", ["get", "kind"], "park"]);
        let key = json!(["get", ["case", test, "title", "short"]]);
        for other in [
            json!(["==", ["get", "kind"], "lake"]),
            json!(["==", ["get", "type"], "park"]),
            json!(["==", ["get", "kind"], "park", ["collator", {"case-sensitive":false}]]),
        ] {
            let e = compile(json!(["coalesce", key, ["case", other, ["get", "a"], ["get", "b"]]]));
            assert!(e.label.is_none());
        }
        let e = compile(json!(["coalesce", key, ["case", test, ["get", "a"], ["get", "b"]], ["get", "c"]]));
        assert!(e.label.is_none());
        let f = feature(json!({"c":"unused"}));
        verify("", e.eval_tree(&EvalContext { feature: Some(&f), ..Default::default() }).unwrap());
    }

    #[test]
    fn concat_limits_and_error_paths_match_the_tree() {
        let e = compile(json!(["concat", ["get", "prefix"], "!", ["get", "name"]]));
        let f = feature(json!({"name":"x".repeat(MAX_BUILT_STRING)}));
        let ctx = EvalContext { feature: Some(&f), ..Default::default() };
        assert!(e.label.as_ref().unwrap().evaluate(&f.properties).is_none());
        assert_eq!(e.try_evaluate(&ctx).unwrap_err(), e.eval_tree(&ctx).unwrap_err());
        let get = compile(json!(["get", "name"]));
        verify(&"x".repeat(MAX_BUILT_STRING), get.evaluate(&ctx));
        assert!(compile(json!(["get", ["to-string", ["get", "k"]]])).label.is_none());
        assert!(compile(json!(["format",["get","name"],{"font-scale":2}])).label.is_none());
    }
}

#[cfg(feature = "archive")]
record!(Label { branches, otherwise });

#[cfg(feature = "archive")]
variants!(Text {
    0 => Property(a),
    1 => StringProperty(a),
    2 => First(a),
    3 => Conditional(a),
    4 => Concat(a),
});

#[cfg(feature = "archive")]
record!(ConditionalKeys { key, expected, yes, no });

#[cfg(feature = "archive")]
variants!(Part {
    0 => Property(a),
    1 => Tested,
    2 => Literal(a),
});
