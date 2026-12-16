//! Reuse a complete set of matching line layers and their paint values within
//! a single tile dictionary. The visitor still sees the original feature order.
use super::*;
use core::ops::Range;

const SAMPLE: usize = 32;
const MAX_GROUPS: usize = 256;
const MAX_VALUES: usize = 2048;
const MAX_KEYS: usize = 15;

pub(super) struct GroupKeys(Vec<String>);

impl GroupKeys {
    pub(super) fn collect(
        layers: usize,
        keys: &[Property],
        filters: &[Arc<crate::Expression>],
        properties: &PropertyPlan,
    ) -> Option<Self> {
        use Paint::*;
        // Limit storage to fixed-size scalar outputs and avoid the grouping
        // overhead on small plans.
        if layers < 8
            || filters.is_empty()
            || !(1..=6).contains(&keys.len())
            || !keys.iter().all(|key| {
                matches!(
                    key,
                    Property::Paint(LineWidth | LineColor | LineOpacity | LineBlur | LineOffset | LineGapWidth)
                )
            })
        {
            return None;
        }
        let allowed = D::FEATURE_PROPERTIES | D::GEOMETRY_TYPE | D::ZOOM;
        let mut names = alloc::collections::BTreeSet::new();
        let expressions = filters.iter().chain(properties.programs.iter().map(|p| &p.expr));
        let direct = properties.direct.iter().filter(|p| p.as_literal().is_none());
        for (deps, keys) in expressions
            .map(|e| (e.dependencies(), e.property_keys()))
            .chain(direct.map(|p| (p.dependencies(), p.property_keys())))
        {
            let PropertyKeys::Known(keys) = keys else { return None };
            if !allowed.contains(deps) {
                return None;
            }
            names.extend(keys);
            if names.len() > MAX_KEYS {
                return None;
            }
        }
        Some(Self(names.into_iter().collect()))
    }
}

impl LayerScan<'_> {
    // Return the processed prefix. The caller sends the untouched suffix to
    // the normal bulk evaluator on a dictionary change or a cache limit.
    pub(super) fn grouped_prefix<'a>(
        &mut self,
        ctx: &mut EvalCtx<'a>,
        features: &'a [Feature],
        visit: &mut impl FnMut(usize, usize, &[Value]),
    ) -> usize {
        let Some(names) = &self.plan.group_keys else {
            return 0;
        };
        if features.len() < SAMPLE || !ctx.globals.zoom.is_finite() || self.filter_zoom.is_some_and(|z| !z.is_finite())
        {
            return 0;
        }
        let Properties::Tags(first) = &features[0].properties else {
            return 0;
        };
        let table = first.table();
        if table.keys.len() > 1024 || table.values.len() > u16::MAX as usize {
            return 0;
        }
        let slots: Vec<_> = table.keys.iter().map(|k| names.0.iter().position(|name| name == &**k)).collect();
        let mut cache = HashMap::<[u16; MAX_KEYS + 1], Range<usize>>::default();
        let mut layers = Vec::new();
        let mut values = Vec::new();
        let width = self.plan.width;
        for (i, feature) in features.iter().enumerate() {
            // If fewer than a quarter of the sample were hits, use bulk filters.
            if (i == SAMPLE && cache.len() > SAMPLE * 3 / 4) || cache.len() == MAX_GROUPS {
                return i;
            }
            let Properties::Tags(tags) = &feature.properties else {
                return i;
            };
            if !Arc::ptr_eq(tags.table(), table) {
                return i;
            }
            let mut key = [0u16; MAX_KEYS + 1];
            key[MAX_KEYS] = feature.geometry_type.map_or(0, |t| t as u16 + 1);
            // Zero means absent. As in Properties::get the last valid tag wins.
            for (k, v) in tags.pairs() {
                if let Some(&Some(slot)) = slots.get(k as usize)
                    && (v as usize) < table.values.len()
                {
                    key[slot] = v as u16 + 1;
                }
            }
            if let Some(range) = cache.get(&key) {
                for row in range.clone() {
                    visit(i, layers[row], &values[row * width..(row + 1) * width]);
                }
                continue;
            }
            ctx.set_feature(feature);
            let start = layers.len();
            self.evaluate(ctx, |layer, row| {
                visit(i, layer, row);
                if values.len() + width <= MAX_VALUES {
                    layers.push(layer);
                    values.extend_from_slice(row);
                }
            });
            if values.len() + width > MAX_VALUES {
                return i + 1;
            }
            cache.insert(key, start..layers.len());
        }
        features.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GeometryType, style::Document};
    use alloc::vec;
    use serde_json::json;

    fn plan(width: serde_json::Value) -> LayerPlan {
        let layers: Vec<_> = (0..8)
            .map(|i| {
                json!({
                    "id": alloc::format!("line-{i}"), "type":"line", "source":"s",
                    "filter":["all",["==",["geometry-type"],"LineString"],["<",["zoom"],11]],
                    "paint":{"line-width":width,"line-offset":i}
                })
            })
            .collect();
        let doc = Document::parse_lenient(json!({"layers": layers}));
        LayerPlan::from_layers(doc.layers(), [Paint::LineWidth, Paint::LineOffset], 10.).unwrap()
    }

    fn features(n: u32, base: f64) -> Vec<Feature> {
        let table = Arc::new(TagTable::new(
            vec!["w".into(), "w".into()],
            (0..n).map(|i| Value::Number(base + i as f64)).collect(),
            (0..n).flat_map(|i| [0, 0, 1, i, 1, u32::MAX]).collect(),
        ));
        (0..n)
            .map(|i| {
                Feature::new(Properties::tags(table.clone(), 6 * i..6 * i + 6))
                    .with_geometry_type(GeometryType::LineString)
            })
            .collect()
    }

    fn check(batch: &[Feature], prefix: usize) {
        let plan = plan(json!(["number", ["get", "w"], 1]));
        let mut scan = plan.scan(12.).with_filter_zoom(10.);
        let ctx = EvalCtx::at_zoom(12.);
        assert_eq!(scan.grouped_prefix(&mut EvalCtx::at_zoom(12.), batch, &mut |_, _, _| {}), prefix);
        let bits = |row: &[Value]| [0, 1].map(|i| row[i].as_f64().unwrap().to_bits());
        let mut expected = Vec::new();
        for (i, f) in batch.iter().enumerate() {
            scan.evaluate(&EvalCtx::at_zoom(12.).with_feature(f), |layer, row| expected.push((i, layer, bits(row))));
        }
        assert!(!expected.is_empty());
        let mut actual = Vec::new();
        scan.evaluate_many(&ctx, batch, |i, layer, row| actual.push((i, layer, bits(row))));
        assert_eq!(expected, actual);
    }

    #[test]
    fn dictionary_change_and_geometry_preserve_row_order() {
        let mut inputs = features(3, 2.);
        inputs.push(inputs[0].clone().with_geometry_type(GeometryType::Point));
        let mut batch: Vec<_> = inputs.into_iter().cycle().take(64).collect();
        batch.extend(features(3, 20.));
        check(&batch, 64);
    }

    #[test]
    fn resume_after_sparse_sample_or_full_value_buffer() {
        let mut inputs = features(300, 1.);
        check(&inputs, SAMPLE);
        inputs.splice(0..0, vec![inputs[0].clone(); SAMPLE]);
        check(&inputs, SAMPLE + MAX_VALUES / (8 * 2));
    }

    #[test]
    fn other_inputs_disable_grouping() {
        for width in [json!(["number", ["id"], 1]), json!(["number", ["get", ["string", ["get", "key"]]], 1])] {
            assert!(plan(width).group_keys.is_none());
        }
    }
}
