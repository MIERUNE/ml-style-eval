//! GeoJSON source options and expressions evaluated by the data provider.

use crate::{Expression, compile_expression, value::js_round};
use serde_json::{Map, Value as Json, json};
use std::sync::Arc;

#[derive(Debug)]
pub struct GeoJsonSource {
    /// A URL or an inline GeoJSON document.
    pub data: Json,
    pub options: GeoJsonOptions,
}

impl GeoJsonSource {
    pub(super) fn parse(mut fields: Map<String, Json>) -> Self {
        let data = fields.remove("data").unwrap_or_default();
        let options = GeoJsonOptions::parse(&Json::Object(fields));
        Self { data, options }
    }
}

/// Buffer and simplification distances are measured in pixels on a 512 px tile.
#[derive(Debug, Clone)]
pub struct GeoJsonOptions {
    pub maxzoom: f64,
    pub buffer: f64,
    pub tolerance: f64,
    pub generate_id: bool,
    pub promote_id: Option<String>,
    pub line_metrics: bool,
    /// Present when the style enables clustering.
    pub cluster: Option<ClusterOptions>,
    /// Evaluated at zoom zero against each feature's properties and ID.
    pub filter: Option<Arc<Expression>>,
}

impl GeoJsonOptions {
    /// Parse source options independently of the potentially large `data` field.
    pub fn parse(source: &Json) -> Self {
        let maxzoom = source["maxzoom"].as_f64().unwrap_or(18.0);
        Self {
            maxzoom,
            buffer: source["buffer"].as_f64().unwrap_or(128.0),
            tolerance: source["tolerance"].as_f64().unwrap_or(0.375),
            generate_id: source["generateId"] == true,
            promote_id: source["promoteId"].as_str().map(str::to_owned),
            line_metrics: source["lineMetrics"] == true,
            cluster: (source["cluster"] == true).then(|| ClusterOptions::parse(source, maxzoom)),
            filter: source_filter(&source["filter"]),
        }
    }
}

// Source filters use boolean expressions. Legacy layer filter syntax is
// handled separately in the layer compiler.
fn source_filter(input: &Json) -> Option<Arc<Expression>> {
    match input {
        Json::Bool(_) => {}
        Json::Array(items) if !items.is_empty() => {}
        _ => return None,
    }
    compile_expression(input, &json!({"type": "boolean"}), None).ok().map(Arc::new)
}

#[derive(Debug, Clone)]
pub struct ClusterOptions {
    pub max_zoom: u8,
    pub min_points: u32,
    pub radius: f64,
    /// Each entry stores the property name, map expression and reduce expression.
    pub properties: Arc<[(Arc<str>, Expression, Expression)]>,
}

impl ClusterOptions {
    fn parse(source: &Json, source_max_zoom: f64) -> Self {
        // Explicit zero selects the default for these cluster options.
        let nonzero = |key: &str| source[key].as_f64().filter(|&value| value != 0.0);
        let max_zoom = nonzero("clusterMaxZoom").map_or(source_max_zoom - 1.0, js_round);
        let properties = source["clusterProperties"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, definition)| cluster_property(name, definition))
            .collect();
        Self {
            max_zoom: max_zoom.clamp(0.0, 30.0) as u8,
            min_points: nonzero("clusterMinPoints").unwrap_or(2.0).max(2.0) as u32,
            radius: nonzero("clusterRadius").unwrap_or(50.0),
            properties,
        }
    }
}

// The style writes [reduce, map]. A string reducer is shorthand for combining
// the accumulated value with the mapped property of the next feature.
fn cluster_property(name: &str, definition: &Json) -> Option<(Arc<str>, Expression, Expression)> {
    let [reducer, mapper, ..] = definition.as_array()?.as_slice() else { return None };
    let map = compile_expression(mapper, &Json::Null, None).ok()?;
    let expanded;
    let reducer = if let Json::String(operator) = reducer {
        expanded = json!([operator, ["accumulated"], ["get", name]]);
        &expanded
    } else {
        reducer
    };
    let reduce = compile_expression(reducer, &Json::Null, None).ok()?;
    Some((Arc::from(name), map, reduce))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_zoom_uses_the_source_default_or_rounds_the_override() {
        for (specified, expected) in [(0., 8), (3.5, 4), (-1., 0), (32., 30)] {
            let options = GeoJsonOptions::parse(&json!({
                "cluster":true, "maxzoom":9, "clusterMaxZoom":specified, "clusterMinPoints":1
            }));
            let cluster = options.cluster.unwrap();
            assert_eq!((cluster.max_zoom, cluster.min_points), (expected, 2));
        }
    }

    #[test]
    fn invalid_cluster_entries_do_not_discard_valid_neighbors() {
        let options = GeoJsonOptions::parse(&json!({
            "cluster": true,
            "clusterProperties": {
                "sum": ["+", ["get", "count"]],
                "short": ["+"],
                "bad": ["unknown", 1],
                "peak": [["max", ["accumulated"], ["get", "peak"]], 3]
            }
        }));
        let cluster = options.cluster.unwrap();
        let names: Vec<_> = cluster.properties.iter().map(|(name, _, _)| name.as_ref()).collect();
        assert_eq!(names, ["sum", "peak"]);
    }
}
