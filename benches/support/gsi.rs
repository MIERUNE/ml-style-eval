//! Synthetic line features for the optional GSI standard style workload.
use super::{Document, Feature, FilterPlan, Properties, Value, black_box, compare_filters, json, now, report};
use ml_style_eval::GeometryType;
use ml_style_eval::TagTable;
use std::sync::Arc;

fn feature(layer: &str, zoom: f64, i: usize) -> Feature {
    let mut attrs = if layer == "RdCL" {
        json!({
            "vt_code": ([2701,2703,2713,2733,2724,2711,2702])[i%7],
            "vt_rdctg": (["国道","市区町村道等","不明"])[i%3],
            "vt_rnkwidth": (["3m-5.5m未満","13m-19.5m未満"])[i%2],
            "vt_motorway": i%2
        })
    } else {
        json!({
            "vt_railstate": (["橋・高架","トンネル","地下","通常","雪覆い"])[i%5],
            "vt_sngldbl": (["駅部分","複線以上","単線"])[i%3],
            "vt_rtcode": (["JR","JR以外","地下鉄","特殊鉄道"])[i%4]
        })
    };
    if zoom >= 17. || i.is_multiple_of(4) {
        attrs["vt_flag17"] = json!(i % 3);
    }
    if !i.is_multiple_of(17) {
        attrs["vt_lvorder"] = if i.is_multiple_of(19) { json!("0") } else { json!((i / 5) % 5) };
    }
    let mut keys = Vec::new();
    let mut values = Vec::new();
    let mut indices = Vec::new();
    for (key, value) in attrs.as_object().unwrap() {
        let n = keys.len() as u32;
        keys.push(key.as_str().into());
        values.push(Value::from_json(value));
        indices.extend([n, n]);
    }
    let end = indices.len() as u32;
    Feature::new(Properties::tags(Arc::new(TagTable::new(keys, values, indices)), 0..end))
        .with_geometry_type(GeometryType::LineString)
}

pub fn measure(doc: &Document) {
    for zoom in [12., 15., 17.] {
        for name in ["RdCL", "RailCL"] {
            let filters: Vec<_> = doc
                .layers()
                .iter()
                .filter(|l| l.source_layer() == Some(name) && l.min_zoom() <= zoom && zoom < l.max_zoom())
                .filter_map(|l| l.filter().cloned())
                .collect();
            if filters.is_empty() {
                continue;
            }
            let features: Vec<_> = (0..240).map(|i| feature(name, zoom, i)).collect();
            let label = format!("{name} z{zoom} ({} filters)", filters.len());
            let mut times = [0.; 9];
            for time in &mut times {
                let start = now();
                let plan = FilterPlan::compile(&filters, zoom);
                *time = now() - start;
                black_box(plan);
            }
            times.sort_unstable_by(f64::total_cmp);
            report(&format!("  {label}: plan setup {:.1} us", times[4] * 1000.));
            let inputs = features.iter().map(|f| (zoom, f)).collect();
            compare_filters(&label, doc, std::iter::once((inputs, filters)));
        }
    }
}
