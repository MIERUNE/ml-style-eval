use super::Document;
use crate::{FilterConstraints, PropertyKeys};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    ops::Range,
};

/// Inputs for one source and source-layer pair across all matching layers.
#[derive(Debug, Clone)]
pub struct SourceRequirements {
    pub properties: PropertyKeys,
    /// Necessary conditions only. A candidate still needs its layer filters.
    pub constraints: FilterConstraints,
    pub layers: Vec<String>,
    /// Spatial expressions need feature coordinates during evaluation.
    pub needs_geometry: bool,
}

pub type StyleRequirements = BTreeMap<(String, Option<String>), SourceRequirements>;

impl Document {
    /// Group potential layer reads by source. The same half-open range is used
    /// for display and filter zoom. Source processing and host reads are excluded.
    pub fn requirements(&self, zooms: Range<f64>) -> StyleRequirements {
        let mut groups = StyleRequirements::new();
        if zooms.is_empty() {
            return groups;
        }
        for layer in &self.layers {
            let Some(source) = &layer.source else { continue };
            let constraints = layer.filter_constraints(zooms.clone());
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
                    group.constraints.union(constraints, &zooms);
                }
            }
        }
        groups
    }
}
