//! Validate the original legacy tree before permissive lowering can hide malformed children.
use super::{J, Report, Structure};

/// The caller checks depth and classifies the entire filter. In particular,
/// children of `none` must use legacy syntax even if they look like expressions.
pub(super) fn check(out: &mut Report, value: &J, path: &str) {
    let Some((operator, args)) = value.as_array().and_then(|items| items.split_first()) else {
        out.error(Structure, path, "Expected a non-empty filter array.");
        return;
    };
    let op = operator.as_str().unwrap_or_default();
    match op {
        "all" | "any" | "none" => {
            for (i, child) in args.iter().enumerate() {
                check(out, child, &format!("{path}[{}]", i + 1));
            }
        }
        "has" | "!has" => {
            if args.len() != 1 {
                out.error(Structure, path, "Expected one property name.");
            } else if !args[0].is_string() {
                out.error(Structure, format!("{path}[1]"), "Expected a property name.");
            }
        }
        "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" | "!in" => {
            if !matches!(op, "in" | "!in") && args.len() != 2 {
                out.error(Structure, path, "Expected a property name and a comparison value.");
            }
            let Some((key, values)) = args.split_first() else { return };
            if !key.is_string() {
                out.error(Structure, format!("{path}[1]"), "Expected a property name.");
            }
            let geometry = key == "$type";
            if geometry && matches!(op, "<" | "<=" | ">" | ">=") {
                out.error(Structure, path, "Ordering comparisons cannot use $type.");
            }
            for (i, item) in values.iter().enumerate() {
                if geometry {
                    if !matches!(item.as_str(), Some("Point" | "LineString" | "Polygon")) {
                        out.error(Structure, format!("{path}[{}]", i + 2), "Expected Point, LineString or Polygon.");
                    }
                } else if !matches!(item, J::String(_) | J::Number(_) | J::Bool(_)) {
                    out.error(Structure, format!("{path}[{}]", i + 2), "Expected a string, number or boolean.");
                }
            }
        }
        _ => out.error(Structure, format!("{path}[0]"), "Expected a legacy filter operator."),
    }
}
