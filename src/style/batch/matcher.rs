//! Owned, layer-major results for filters over properties and geometry types.
use super::{
    D, DEFAULT_TILE_BUDGET, Environment, Feature, HashMap, Layer, LayerPlan, LayerScan, Properties, tiles::TileCache,
};
use crate::{
    GeometryType, PropertyRef, Value,
    analysis::{EqualityKey, FilterInputs},
    sync::{Mutex, try_lock},
};
use alloc::{string::String, sync::Arc, vec, vec::Vec};

mod group;
pub use group::FilterGroup;

fn supported(inputs: D) -> bool {
    (D::FEATURE_PROPERTIES | D::GEOMETRY_TYPE | D::ZOOM).contains(inputs)
}

const MAX_KEYS: usize = 16;
const SAMPLE: usize = 64;

/// A filter needs more than properties, geometry type and zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatcherError {
    /// Zero-based position of the first unsupported layer.
    pub layer: usize,
    /// All inputs read by this filter.
    pub dependencies: D,
}
impl core::fmt::Display for MatcherError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "layer {} requires additional filter inputs ({:?})", self.layer, self.dependencies)
    }
}
impl core::error::Error for MatcherError {}

/// Select feature indices for each layer of a single source and source-layer.
/// Select visible layers before construction. Use [`LayerPlan`] for paint or spatial filters.
pub struct Matcher {
    rows: Arc<[usize]>,
    row_count: usize,
    all: Option<usize>,
    by_key: HashMap<String, HashMap<EqualityKey, usize>>,
    // Map the compact residual plan back to output lists.
    slots: Vec<usize>,
    classes: Option<FilterInputs>,
    remaining: Option<LayerPlan>,
    warm: Mutex<Option<TileCache>>,
}

/// Owned indices into the original input. Each list is in ascending feature order.
#[derive(Debug)]
pub struct Matches {
    indices: Vec<Vec<usize>>,
    rows: Arc<[usize]>,
    len: usize,
}
impl Matches {
    /// Feature indices for a layer in the order supplied to [`Matcher::new`],
    /// or at [`FilterGroup::slot`] for grouped evaluation.
    ///
    /// # Panics
    /// Panics if the layer index is out of bounds.
    pub fn features(&self, layer: usize) -> &[usize] {
        &self.indices[self.rows[layer]]
    }

    /// Indices matching at least one layer, in input order without duplicates.
    pub fn union(&self) -> Vec<usize> {
        let mut keep = vec![false; self.len];
        for row in &self.indices {
            for &i in row {
                keep[i] = true;
            }
        }
        keep.into_iter().enumerate().filter_map(|(i, ok)| ok.then_some(i)).collect()
    }
}

impl Matcher {
    /// Compile filters in layer order. Unfiltered layers match every feature.
    ///
    /// # Errors
    /// Returns the first layer that reads inputs beyond properties, geometry type and zoom.
    pub fn new<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> Result<Self, MatcherError> {
        let mut by_key: HashMap<String, HashMap<EqualityKey, usize>> = HashMap::default();
        let mut rows = Vec::new();
        let mut all = None;
        let mut slots = Vec::new();
        let mut other = Vec::new();
        let mut row_count = 0;
        let mut allocate = || {
            let slot = row_count;
            row_count += 1;
            slot
        };
        for (layer, l) in layers.into_iter().enumerate() {
            let Some(filter) = l.filter() else {
                rows.push(*all.get_or_insert_with(&mut allocate));
                continue;
            };
            let dependencies = filter.dependencies();
            if !supported(dependencies) {
                return Err(MatcherError { layer, dependencies });
            }
            let row = if let Some(eq) = filter.filter_equality()
                && eq.exact
                && let Some(key) = PropertyRef::from(eq.value).equality_key()
            {
                *by_key.entry(eq.key.into()).or_default().entry(key).or_insert_with(&mut allocate)
            } else {
                let slot = allocate();
                other.push(l);
                slots.push(slot);
                slot
            };
            rows.push(row);
        }
        let classes = class_inputs(&other);
        let remaining = (!other.is_empty()).then(|| LayerPlan::filters_only(other));
        Ok(Self { rows: rows.into(), row_count, all, by_key, slots, classes, remaining, warm: Mutex::new(None) })
    }

    /// Bind the filter zoom for this worker. Scans may run concurrently.
    pub fn scan<'a>(&'a self, env: &Environment<'a>) -> MatcherScan<'a> {
        MatcherScan { matcher: self, remaining: self.remaining.as_ref().map(|p| p.scan(env)) }
    }
}

/// Worker-local buffers bound to a [`Matcher`] and an environment.
pub struct MatcherScan<'a> {
    matcher: &'a Matcher,
    remaining: Option<LayerScan<'a>>,
}

impl MatcherScan<'_> {
    /// Match a slice without retaining it. The accessor must return the same
    /// properties and type for repeated calls on the same feature during evaluation.
    pub fn evaluate_many<T>(&mut self, features: &[T], parts: impl Fn(&T) -> (&Properties, GeometryType)) -> Matches {
        let m = self.matcher;
        let mut indices = vec![Vec::new(); m.row_count];
        if let Some(row) = m.all {
            indices[row].extend(0..features.len());
        }
        for (key, map) in &m.by_key {
            for (i, f) in features.iter().enumerate() {
                if let Some(v) = parts(f).0.get(key).unwrap_or(PropertyRef::Null).equality_key()
                    && let Some(&slot) = map.get(&v)
                {
                    indices[slot].push(i);
                }
            }
        }
        if let Some(scan) = &mut self.remaining {
            let make = |f: &T| {
                let (p, k) = parts(f);
                Feature::new(p.clone()).with_geometry_type(k)
            };
            if let Some(info) = &m.classes
                && let Some((ids, first)) = classify(features, &parts, info, m.slots.len())
            {
                let input: Vec<_> = first.iter().map(|&i| make(&features[i])).collect();
                let mut hits = vec![Vec::new(); first.len()];
                scan.evaluate_many(&input, |i, s, _| hits[i].push(m.slots[s])).expect("validated matcher inputs");
                for (i, id) in ids.into_iter().enumerate() {
                    for &slot in &hits[id] {
                        indices[slot].push(i);
                    }
                }
            } else {
                let input: Vec<_> = features.iter().map(make).collect();
                // Only zoom and feature inputs can vary. TileCache::prepare invalidates
                // both zooms. Never hold a lock during evaluation or user callbacks.
                let reuse = scan.plan.group_keys.is_some()
                    && input.len() >= super::grouped::SAMPLE
                    && matches!(input[0].properties, Properties::Tags(_));
                if reuse && let Some(cache) = try_lock(&m.warm).and_then(|mut slot| slot.take()) {
                    scan.tiles = cache;
                }
                scan.evaluate_many(&input, |i, s, _| indices[m.slots[s]].push(i)).expect("validated matcher inputs");
                if reuse
                    && let Some(mut slot) = try_lock(&m.warm)
                    && slot.is_none()
                {
                    *slot = Some(core::mem::replace(&mut scan.tiles, TileCache::new(DEFAULT_TILE_BUDGET)));
                }
            }
        }
        Matches { indices, rows: m.rows.clone(), len: features.len() }
    }
}

fn class_inputs(layers: &[&Layer]) -> Option<FilterInputs> {
    let mut properties = Vec::new();
    let mut geometry_type = false;
    for l in layers {
        let inputs = l.filter()?.filter_inputs()?;
        properties.extend(inputs.properties);
        geometry_type |= inputs.geometry_type;
    }
    properties.sort_unstable();
    properties.dedup();
    (properties.len() <= MAX_KEYS).then_some(FilterInputs { properties, geometry_type })
}

// Object-backed inputs have no shared tag dictionary. Intern scalars locally,
// preserving missing vs null and signed zeros. Fall back for non-scalar values.
fn classify<T>(
    features: &[T],
    parts: &impl Fn(&T) -> (&Properties, GeometryType),
    info: &FilterInputs,
    width: usize,
) -> Option<(Vec<usize>, Vec<usize>)> {
    if features.len() < 2 {
        return None;
    }
    #[derive(Hash, PartialEq, Eq)]
    enum Scalar<'a> {
        Null,
        Bool(bool),
        Number(u64),
        String(&'a str),
    }
    let mut seen = HashMap::default();
    let mut values = HashMap::default();
    let mut ids = Vec::with_capacity(features.len());
    let mut first = Vec::new();
    for (i, f) in features.iter().enumerate() {
        let (Properties::Object(o), k) = parts(f) else { return None };
        let mut key = [u32::MAX; MAX_KEYS + 1];
        for (word, name) in key.iter_mut().zip(&info.properties) {
            let scalar = match o.get(name) {
                None => continue,
                Some(Value::Null) => Scalar::Null,
                Some(Value::Bool(b)) => Scalar::Bool(*b),
                Some(Value::Number(n)) => Scalar::Number(n.to_bits()),
                Some(Value::String(s)) => Scalar::String(s),
                _ => return None,
            };
            let next = u32::try_from(values.len()).ok()?;
            if next == u32::MAX {
                return None;
            }
            *word = *values.entry(scalar).or_insert(next);
        }
        if info.geometry_type {
            key[MAX_KEYS] = k as u32;
        }
        ids.push(*seen.entry(key).or_insert_with(|| {
            first.push(i);
            first.len() - 1
        }));
        if ids.len() == SAMPLE && (SAMPLE - seen.len()) * 4 * width < SAMPLE {
            return None;
        }
    }
    (first.len() < ids.len()).then_some((ids, first))
}
