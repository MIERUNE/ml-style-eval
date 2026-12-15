use super::Document;
use crate::{FilterConstraints, PropertyKeys};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    ops::Range,
};

/// Inputs for one source and source-layer pair across all matching layers.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SourceRequirements {
    /// Attributes required by at least one matching layer.
    pub properties: PropertyKeys,
    /// Necessary conditions only. A candidate still needs its layer filters.
    pub constraints: FilterConstraints,
    /// IDs of layers contributing to these requirements.
    pub layers: Vec<String>,
    /// Spatial expressions need feature coordinates during evaluation.
    pub needs_geometry: bool,
}

/// Requirements indexed by source ID and optional source-layer name.
pub type StyleRequirements = BTreeMap<(String, Option<String>), SourceRequirements>;

impl Document {
    /// Group potential layer reads by source. The same half-open range is used
    /// for display and filter zoom. Source processing and host reads are excluded.
    pub fn requirements(&self, zooms: Range<f64>) -> StyleRequirements {
        self.collect_requirements(zooms, None)
    }

    /// Use independent half-open ranges for layer visibility and filter evaluation.
    /// Returned constraint ranges refer to filter zoom. Include every display zoom
    /// that can reuse the tile, and use `z..z.next_up()` for a single tile zoom.
    /// This assumes every pair of zooms is possible, so it can retain extra inputs.
    pub fn requirements_with_filter_zooms(&self, display: Range<f64>, filters: Range<f64>) -> StyleRequirements {
        self.collect_requirements(display, Some(filters))
    }

    fn collect_requirements(&self, zooms: Range<f64>, filters: Option<Range<f64>>) -> StyleRequirements {
        let mut groups = StyleRequirements::new();
        if zooms.is_empty() || filters.as_ref().is_some_and(Range::is_empty) {
            return groups;
        }
        for layer in &self.layers {
            let Some(source) = &layer.source else { continue };
            let constraints = if let Some(domain) = &filters {
                if layer.minzoom.max(zooms.start) >= layer.maxzoom.min(zooms.end) {
                    continue;
                }
                layer.constraints_at_filter_zooms(domain.clone())
            } else {
                layer.filter_constraints(zooms.clone())
            };
            if constraints.is_impossible() {
                continue;
            }
            let needs_geometry = layer.needs_geometry || layer.has_uncompiled_inputs;
            match groups.entry((source.clone(), layer.source_layer.clone())) {
                Entry::Vacant(slot) => {
                    slot.insert(SourceRequirements {
                        properties: layer.property_keys(),
                        constraints,
                        layers: vec![layer.id.clone()],
                        needs_geometry,
                    });
                }
                Entry::Occupied(mut slot) => {
                    let group = slot.get_mut();
                    group.layers.push(layer.id.clone());
                    group.needs_geometry |= needs_geometry;
                    if let PropertyKeys::Known(keys) = &mut group.properties {
                        match layer.property_keys() {
                            PropertyKeys::Known(more) => keys.extend(more),
                            PropertyKeys::All => group.properties = PropertyKeys::All,
                        }
                    }
                    group.constraints.union(constraints, filters.as_ref().unwrap_or(&zooms));
                }
            }
        }
        groups
    }
}
