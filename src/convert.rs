//! Lower legacy style functions to expression JSON for the expression parser.
//! The style evaluator uses the same stop groups directly in `LegacyFunction`.

use crate::{hash::IndexMap, style::token_ranges};
use serde_json::{Value as J, json};

pub fn is_function(input: &J) -> bool {
    input.is_object()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FunctionType {
    Identity,
    Categorical,
    Interval,
    Exponential,
}

impl FunctionType {
    pub(crate) fn parse(params: &J, interpolated: bool) -> Option<Self> {
        match params["type"].as_str() {
            Some("identity") => Some(Self::Identity),
            Some("categorical") => Some(Self::Categorical),
            Some("interval") => Some(Self::Interval),
            Some("exponential") => Some(Self::Exponential),
            Some(_) => None,
            None if interpolated => Some(Self::Exponential),
            None => Some(Self::Interval),
        }
    }
}

pub(crate) type Stop<'a> = (&'a J, &'a J);

pub(crate) fn stops(rows: &[J]) -> impl ExactSizeIterator<Item = Stop<'_>> + Clone {
    rows.iter().map(|row| (&row[0], &row[1]))
}

// Preserve first-seen zoom order even for interleaved input. Conversion keeps the
// original JSON zoom labels, while runtime lookup uses numeric zooms.
pub(crate) fn by_zoom<'a, K: std::hash::Hash + Eq>(
    rows: &'a [J],
    key: impl Fn(&'a J) -> K,
) -> IndexMap<K, Vec<Stop<'a>>> {
    let mut groups = IndexMap::<K, Vec<_>>::default();
    for (input, output) in stops(rows) {
        groups.entry(key(&input["zoom"])).or_default().push((&input["value"], output));
    }
    groups
}

fn output_expression(value: &J) -> J {
    match value {
        J::Object(_) | J::Array(_) => J::Array(vec!["literal".into(), value.clone()]),
        _ => value.clone(),
    }
}

/// Convert a legacy function without evaluating it or binding feature data.
///
/// Like GL JS's `convertFunction`, composite functions use a linear zoom curve
/// for interpolated properties and a step curve otherwise. Inner curves use
/// base one. Conversion can therefore change values when `base` differs from one.
/// [`crate::style::migrate`] leaves composite functions unchanged.
pub fn convert_function(params: &J, spec: &J) -> J {
    let function = LegacyExpressionBuilder { params, spec };
    let Some(rows) = params["stops"].as_array() else {
        return function.build_identity();
    };
    let interpolated = spec["expression"]["interpolated"] == true;
    let kind = FunctionType::parse(params, interpolated);
    if rows.first().is_some_and(|row| row[0].is_object()) {
        // The outer curve follows the property declaration. The inner curves
        // always use the default base, even if the function specifies one.
        let outer = if interpolated { FunctionType::Exponential } else { FunctionType::Interval };
        let groups = by_zoom(rows, |z| z);
        return function.build_curve(
            outer,
            json!(["zoom"]),
            1.0,
            groups
                .into_iter()
                .map(|(zoom, group)| (zoom, function.build_property_function(kind, group.into_iter(), 1.0))),
        );
    }
    let base = params["base"].as_f64().unwrap_or(1.0);
    if params.get("property").is_some() {
        return function.build_property_function(kind, stops(rows), base);
    }
    let Some(kind @ (FunctionType::Interval | FunctionType::Exponential)) = kind else {
        return J::Null;
    };
    let tokens = spec["tokens"] == true;
    function.build_curve(
        kind,
        json!(["zoom"]),
        base,
        stops(rows).map(|(zoom, output)| {
            let result = match output {
                J::String(text) if tokens => convert_token_string(text),
                _ => output_expression(output),
            };
            (zoom, result)
        }),
    )
}

struct LegacyExpressionBuilder<'a> {
    params: &'a J,
    spec: &'a J,
}

impl LegacyExpressionBuilder<'_> {
    fn property_lookup(&self) -> J {
        json!(["get", self.params["property"]])
    }

    fn build_identity(&self) -> J {
        let ty = self.spec["type"].as_str().unwrap_or_default();
        let lookup = self.property_lookup();
        let Some(default) = self.params.get("default") else {
            return if ty == "string" { J::Array(vec!["string".into(), lookup]) } else { lookup };
        };
        let args = match ty {
            "enum" => {
                let labels = match &self.spec["values"] {
                    J::Object(values) => values.keys().cloned().map(J::String).collect(),
                    J::Array(values) => values.clone(),
                    _ => Vec::new(),
                };
                vec!["match".into(), lookup, J::Array(labels), self.property_lookup(), default.clone()]
            }
            "array" => {
                vec![
                    "array".into(),
                    self.spec["value"].clone(),
                    self.spec["length"].clone(),
                    lookup,
                    output_expression(default),
                ]
            }
            "color" => vec!["to-color".into(), lookup, output_expression(default)],
            _ => vec![ty.into(), lookup, output_expression(default)],
        };
        J::Array(args)
    }

    fn build_property_function<'a>(
        &self,
        kind: Option<FunctionType>,
        rows: impl ExactSizeIterator<Item = Stop<'a>>,
        base: f64,
    ) -> J {
        let Some(kind) = kind else { return J::Null };
        match kind {
            FunctionType::Identity => J::Null,
            FunctionType::Categorical => {
                let mut rows = rows.peekable();
                let boolean = rows.peek().is_some_and(|(label, _)| label.is_boolean());
                let mut args = Vec::with_capacity(rows.len() * 2 + 3);
                if boolean {
                    args.push("case".into());
                    for (label, output) in rows {
                        args.push(J::Array(vec!["==".into(), self.property_lookup(), label.clone()]));
                        args.push(output_expression(output));
                    }
                } else {
                    args.extend(["match".into(), self.property_lookup()]);
                    append_distinct_stops(&mut args, rows.map(|(label, output)| (label, output_expression(output))));
                }
                args.push(match self.params.get("default").or_else(|| self.spec.get("default")) {
                    Some(value) => output_expression(value),
                    None if self.spec["type"] == "resolvedImage" => "".into(),
                    None => J::Null,
                });
                J::Array(args)
            }
            FunctionType::Interval | FunctionType::Exponential => {
                let input = J::Array(vec!["number".into(), self.property_lookup()]);
                let curve =
                    self.build_curve(kind, input, base, rows.map(|(label, output)| (label, output_expression(output))));
                match self.params.get("default") {
                    Some(default) => J::Array(vec![
                        "case".into(),
                        json!(["==", ["typeof", self.property_lookup()], "number"]),
                        curve,
                        output_expression(default),
                    ]),
                    None => curve,
                }
            }
        }
    }

    fn build_curve<'a>(
        &self,
        kind: FunctionType,
        input: J,
        base: f64,
        mut rows: impl ExactSizeIterator<Item = (&'a J, J)>,
    ) -> J {
        let mut args = Vec::with_capacity(3 + 2 * rows.len());
        if kind == FunctionType::Interval {
            args.extend(["step".into(), input]);
            // The first output is the default, with no corresponding label.
            if let Some((_, initial)) = rows.next() {
                if rows.len() == 0 {
                    // A valid step needs at least one threshold.
                    args.extend([initial.clone(), 0.into(), initial]);
                } else {
                    args.push(initial);
                }
            }
        } else {
            let op = match self.params["colorSpace"].as_str() {
                Some("hcl") => "interpolate-hcl",
                Some("lab") => "interpolate-lab",
                Some("oklch") => "interpolate-oklch",
                Some("oklab") => "interpolate-oklab",
                _ => "interpolate",
            };
            let method = if base == 1.0 { json!(["linear"]) } else { json!(["exponential", base]) };
            args.extend([op.into(), method, input]);
        }
        append_distinct_stops(&mut args, rows);
        J::Array(args)
    }
}

// Keep the first output in each run of equal labels without reordering the stops.
fn append_distinct_stops<'a>(args: &mut Vec<J>, rows: impl Iterator<Item = (&'a J, J)>) {
    let mut previous = None;
    for (label, output) in rows {
        if previous != Some(label) {
            args.extend([label.clone(), output]);
            previous = Some(label);
        }
    }
}

/// Compile the same token ranges used for layout substitution and property discovery.
pub fn convert_token_string(text: &str) -> J {
    let mut parts = Vec::new();
    let mut cursor = 0;
    for key in token_ranges(text) {
        let get = json!(["get", &text[key.clone()]]);
        if key.start == 1 && key.end + 1 == text.len() {
            return J::Array(vec!["to-string".into(), get]);
        }
        if parts.is_empty() {
            parts.push("concat".into());
        }
        if cursor < key.start - 1 {
            parts.push(text[cursor..key.start - 1].into());
        }
        parts.push(get);
        cursor = key.end + 1;
    }
    if parts.is_empty() {
        return text.into();
    }
    if cursor < text.len() {
        parts.push(text[cursor..].into());
    }
    J::Array(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(convert_token_string("a {b} c"), json!(["concat", "a ", ["get", "b"], " c"]));
        assert_eq!(convert_token_string("{b}"), json!(["to-string", ["get", "b"]]));
        assert_eq!(convert_token_string("plain"), json!("plain"));
        assert_eq!(convert_token_string("{a}{b}"), json!(["concat", ["get", "a"], ["get", "b"]]));
    }
}
