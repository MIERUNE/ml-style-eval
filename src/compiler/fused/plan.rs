//! Plan a single pass over a source layer at a known filter zoom.
use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
mod many;

use super::{BoundDictionary, FILTERS, FilterBatch, enabled};
use crate::hash::Map;
use crate::{CanonicalTileId, Environment, Feature, GeometryType};
use crate::{Dependencies, EvalContext, Expr, Expression, FilterConstraints, Value};
use alloc::{collections::BTreeMap, sync::Arc};
use core::ops::Range;

/// A reusable set of filters in input order. Build once per source layer and
/// range of filter zooms. The plan shares ownership of the expressions and
/// can outlive the document.
/// The caller selects layers by display zoom separately.
///
/// ```
/// use ml_style_vm::{EvalContext, Feature, plan::FilterPlan, compile_filter};
/// use serde_json::json;
///
/// let roads = compile_filter(&json!(["step", ["zoom"], false, 14, ["has", "class"], 17, false]), None).unwrap();
/// let plan = FilterPlan::compile(&[std::sync::Arc::new(roads)], 15.);
/// assert_eq!(plan.zoom_range(), 14.0..17.0);
/// let feature = Feature::default();
/// let mut ctx = EvalContext::new(&feature);
/// ctx.set_zoom(16.);
/// let mut results = [true];
/// plan.evaluate(&ctx, &mut results);
/// assert_eq!(results, [false]);
/// ```
#[derive(Debug)]
pub struct FilterPlan {
    filters: Vec<Arc<Expression>>,
    zooms: Range<f64>,
    common: Group,
    dispatch: Option<(String, Map<Key, Arc<Group>>)>,
    batch_inputs: crate::sync::OnceLock<Option<many::Inputs>>,
}

#[derive(Default, Debug)]
struct Group {
    indices: Vec<usize>,
    batches: Vec<(Range<usize>, FilterBatch)>,
}

// Hash only primitive get results. Missing keys read as null, and strict
// equality distinguishes types, merges signed zeros and never matches NaN.
#[derive(Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "archive", derive(PartialOrd, Ord))]
enum Key {
    Null,
    Boolean(bool),
    Number(u64),
    String(Arc<str>),
}

impl Key {
    fn new(value: crate::PropertyRef<'_>) -> Option<Self> {
        use crate::PropertyRef as P;
        Some(match value {
            P::Null => Self::Null,
            P::Bool(b) => Self::Boolean(b),
            P::Number(n) if !n.is_nan() => Self::Number(crate::hash::number_key(n)),
            P::String(s) => Self::String(s.to_shared()),
            _ => return None,
        })
    }
}

// Intersect the selected stop intervals. A zoom used outside a direct
// step may be continuous, so limit reuse to the requested value.
fn restrict_zooms(e: &Expr, z: f64, range: &mut Range<f64>) {
    if let Some((selected, interval)) = crate::compiler::zoom_step(e, z) {
        range.start = range.start.max(interval.start);
        range.end = range.end.min(interval.end);
        restrict_zooms(selected, z, range);
    } else if e.compound_name() == Some("zoom") {
        *range = z..z.next_up();
    } else {
        e.each_child(|child| restrict_zooms(child, z, range));
    }
}

// Pick the property that rules out the most filters in the worst case.
// Each filter counts once, even when many values can select it.
fn dispatch(bounds: &[FilterConstraints], filters: &[Arc<Expression>]) -> Option<(String, Map<Key, Group>)> {
    // Cap extra index entries across all candidate properties. Keep short
    // compilable lists in their original batches.
    let mut remaining = 4096;
    let mut candidates = BTreeMap::<&str, (usize, Map<Key, Group>)>::new();
    for (i, c) in bounds.iter().enumerate().filter(|(_, c)| !c.is_impossible()) {
        for (name, values) in c.finite_properties() {
            if values.len() > 1 {
                if FilterBatch::supports(&filters[i]) || values.len() > remaining {
                    continue;
                }
                remaining -= values.len();
            }
            if values.iter().any(|v| Key::new(v.into()).is_none()) {
                continue;
            }
            let (count, groups) = candidates.entry(name).or_default();
            *count += 1;
            for v in values {
                groups.entry(Key::new(v.into()).unwrap()).or_default().indices.push(i);
            }
        }
    }
    let mut best = None;
    // Require at least two avoided predicates. Prefer the first key on ties.
    let mut saved = 1;
    for (name, (count, groups)) in candidates {
        let n = count - groups.values().map(|g| g.indices.len()).max().unwrap_or(0);
        if n > saved {
            best = Some((name.to_owned(), groups));
            saved = n;
        }
    }
    best
}

// Layer scans keep their interval alive even after eviction.
enum PlanRef<'a> {
    Borrowed(&'a FilterPlan),
    Shared(Arc<FilterPlan>),
}

impl PlanRef<'_> {
    fn get(&self) -> &FilterPlan {
        match self {
            Self::Borrowed(plan) => plan,
            Self::Shared(plan) => plan,
        }
    }
}

/// Worker-local dictionary bindings for one plan. Reuse across features and tiles.
pub struct FilterScan<'a> {
    worker: FilterWorker<'a>,
    environment: Environment<'a>,
    tile: Option<CanonicalTileId>,
}

impl<'a> FilterScan<'a> {
    /// Set or clear the fallback tile for features with unbound geometry.
    pub fn set_tile(&mut self, tile: impl Into<Option<CanonicalTileId>>) {
        self.tile = tile.into();
    }

    fn context(&self) -> EvalContext<'a> {
        let mut ctx = EvalContext::from(&self.environment);
        ctx.canonical = self.tile;
        ctx
    }

    /// Evaluate one feature in filter order, as in [FilterPlan::evaluate].
    pub fn evaluate(&mut self, feature: &Feature, out: &mut [bool]) -> usize {
        self.evaluate_with_state(feature, None, out)
    }

    /// Evaluate one feature with its current state.
    pub fn evaluate_with_state<'f>(
        &mut self,
        feature: &'f Feature,
        state: impl Into<Option<&'f crate::Object>>,
        out: &mut [bool],
    ) -> usize {
        let mut ctx = self.context().with_feature(feature);
        ctx.set_feature_state(state.into());
        self.worker.evaluate(&ctx, out)
    }

    /// Evaluate features without feature state, as in [FilterPlan::evaluate_many].
    /// Returns the number of rows copied within this call.
    ///
    /// # Panics
    /// Panics unless the output has one boolean per feature and filter.
    pub fn evaluate_many(&mut self, features: &[Feature], out: &mut [bool]) -> usize {
        let ctx = self.context();
        self.worker.evaluate_many(&ctx, features, out)
    }
}

pub(crate) struct FilterWorker<'a> {
    plan: PlanRef<'a>,
    cache: ScanCache,
    many: Option<Box<many::Scratch>>,
}

#[derive(Default)]
struct ScanCache {
    batches: Vec<BoundDictionary>,
    individual: Vec<BoundDictionary>,
}

impl ScanCache {
    fn slot(slots: &mut Vec<BoundDictionary>, i: usize) -> &mut BoundDictionary {
        if slots.len() <= i {
            slots.resize_with(i + 1, BoundDictionary::default);
        }
        &mut slots[i]
    }
}

impl FilterWorker<'_> {
    pub(crate) fn shared(plan: Arc<FilterPlan>) -> Self {
        Self { plan: PlanRef::Shared(plan), cache: ScanCache::default(), many: None }
    }

    #[cfg(test)]
    pub(crate) fn filter_plan(&self) -> &FilterPlan {
        self.plan.get()
    }

    /// Equivalent to [`FilterPlan::evaluate`] with worker-local MVT caches.
    pub fn evaluate(&mut self, ctx: &EvalContext, out: &mut [bool]) -> usize {
        self.plan.get().evaluate_local(ctx, out, Some(&mut self.cache))
    }
}

impl FilterPlan {
    /// Number of booleans per feature for [Self::evaluate] and [Self::evaluate_many].
    pub fn filter_count(&self) -> usize {
        self.filters.len()
    }

    /// Bind a worker to the environment’s filter zoom, or its display zoom if unset.
    /// A zoom outside [Self::zoom_range] falls back to individual evaluation.
    pub fn scan<'a>(&'a self, env: &Environment<'a>) -> FilterScan<'a> {
        let mut environment = env.clone();
        environment.globals.zoom = env.filter_zoom.unwrap_or(env.globals.zoom);
        FilterScan { worker: self.worker(), environment, tile: None }
    }

    fn worker(&self) -> FilterWorker<'_> {
        FilterWorker { plan: PlanRef::Borrowed(self), cache: ScanCache::default(), many: None }
    }

    /// Specialize zoom steps, rule out impossible filters, and group filters
    /// that require different values of one property. Other filters run for
    /// every feature. No sorting or eligibility checks are needed by callers.
    pub fn compile(filters: &[Arc<Expression>], zoom: f64) -> Self {
        let mut plan = Self {
            filters: filters.to_vec(),
            zooms: f64::NEG_INFINITY..f64::INFINITY,
            common: Group::default(),
            dispatch: None,
            batch_inputs: crate::sync::OnceLock::new(),
        };
        if !zoom.is_finite() || enabled() & FILTERS == 0 {
            plan.zooms = 0.0..0.0;
            return plan;
        }
        for f in filters {
            if f.dependencies().contains(Dependencies::ZOOM) {
                restrict_zooms(&f.expr, zoom, &mut plan.zooms);
            }
        }
        let domain = zoom..zoom.next_up();
        let bounds: Vec<_> = filters
            .iter()
            .map(|f| {
                // Image callbacks can change between calls. Keep these filters in
                // input order, even if a later condition proves they cannot match.
                if f.dependencies().contains(Dependencies::AVAILABLE_IMAGES) {
                    FilterConstraints::unrestricted(&domain)
                } else {
                    f.filter_constraints(domain.clone())
                }
            })
            .collect();

        let mut common: Vec<_> = bounds.iter().map(|c| !c.is_impossible()).collect();
        if let Some((key, mut groups)) = dispatch(&bounds, filters) {
            for g in groups.values_mut() {
                for &i in &g.indices {
                    common[i] = false;
                }
                // Compile each filter at most once. Shared candidates keep
                // their original expressions and run only for matching values.
                g.compile(filters, zoom, |i| matches!(bounds[i].property_values(&key), Some([_])));
            }
            plan.dispatch = Some((key, groups.into_iter().map(|(k, g)| (k, Arc::new(g))).collect()));
        }
        plan.common.indices.extend((0..filters.len()).filter(|&i| common[i]));
        plan.common.compile(filters, zoom, |_| true);
        plan
    }

    /// Half-open range of finite filter zooms that can reuse this plan.
    pub fn zoom_range(&self) -> Range<f64> {
        self.zooms.clone()
    }

    /// The property used to select a group, if any.
    pub fn dispatch_key(&self) -> Option<&str> {
        self.dispatch.as_ref().map(|(key, _)| key.as_str())
    }

    /// Write one boolean per input expression, replacing all previous results.
    /// Returns the number of results determined without individual evaluation.
    /// Outside the plan's zoom range, all filters run individually.
    ///
    /// # Panics
    /// Panics if the output length differs from the number of input expressions.
    pub fn evaluate(&self, ctx: &EvalContext, out: &mut [bool]) -> usize {
        self.evaluate_local(ctx, out, None)
    }
    fn evaluate_local(&self, ctx: &EvalContext, out: &mut [bool], mut cache: Option<&mut ScanCache>) -> usize {
        assert_eq!(out.len(), self.filters.len());
        let z = ctx.environment.globals.zoom;
        let Some(feature) = ctx.feature.filter(|_| z.is_finite() && self.zooms.contains(&z)) else {
            for (i, (f, dst)) in self.filters.iter().zip(out).enumerate() {
                *dst = matches!(
                    f.evaluate_local(ctx, cache.as_deref_mut().map(|c| ScanCache::slot(&mut c.individual, i))),
                    Value::Bool(true)
                );
            }
            return 0;
        };
        if self.common.indices.len() != out.len() {
            out.fill(false);
        }
        let mut individual = self.common.run(&self.filters, ctx, feature, out, cache.as_deref_mut());
        if let Some((key, groups)) = &self.dispatch
            && let Some(value) = Key::new(feature.properties.get(key).unwrap_or(crate::PropertyRef::Null))
            && let Some(group) = groups.get(&value)
        {
            individual += group.run(&self.filters, ctx, feature, out, cache);
        }
        out.len() - individual
    }
}

impl Group {
    fn compile(&mut self, filters: &[Arc<Expression>], zoom: f64, unique: impl Fn(usize) -> bool) {
        let eligible = |i: &usize| {
            unique(*i)
                && !filters[*i].dependencies().contains(Dependencies::AVAILABLE_IMAGES)
                && FilterBatch::can_specialize(&filters[*i])
        };
        self.indices.sort_by_key(|i| !eligible(i));
        let selected: Vec<_> = self.indices.iter().take_while(|i| eligible(i)).map(|&i| filters[i].as_ref()).collect();
        self.batches = FilterBatch::compile_batches(&selected, Some(zoom));
    }

    fn run(
        &self,
        filters: &[Arc<Expression>],
        ctx: &EvalContext,
        feature: &crate::Feature,
        out: &mut [bool],
        mut cache: Option<&mut ScanCache>,
    ) -> usize {
        let mut individual = self.indices.len();
        let mut next = 0;
        for (range, batch) in &self.batches {
            // Only filters unique to this group can enter a batch. Its first
            // filter therefore identifies the batch across the whole plan.
            let local = cache.as_deref_mut().map(|c| ScanCache::slot(&mut c.batches, self.indices[range.start]));
            let mask = batch.run(
                ctx.environment.globals.zoom,
                feature.geometry_type.map(GeometryType::as_str),
                &feature.properties,
                local,
            );
            if mask.0 == super::FALLBACK {
                continue;
            }
            for &i in &self.indices[next..range.start] {
                out[i] = matches!(
                    filters[i].evaluate_local(ctx, cache.as_deref_mut().map(|c| ScanCache::slot(&mut c.individual, i))),
                    Value::Bool(true)
                );
            }
            for (slot, &i) in batch.slots().zip(&self.indices[range.clone()]) {
                out[i] = mask.0 & slot.0 != 0;
            }
            individual -= range.len();
            next = range.end;
        }
        for &i in &self.indices[next..] {
            out[i] = matches!(
                filters[i].evaluate_local(ctx, cache.as_deref_mut().map(|c| ScanCache::slot(&mut c.individual, i))),
                Value::Bool(true)
            );
        }
        individual
    }
}

#[cfg(feature = "archive")]
mod wire_schema {
    use super::*;
    use crate::archive::{Corrupt, Reader, Result, Wire, Writer};
    variants!(Key {
        0 => Null, 1 => Boolean(a), 2 => Number(a), 3 => String(a),
    });
    record!(Group { indices, batches });
    impl Wire for Arc<Group> {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(self.as_ref())
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            r.claim(core::mem::size_of::<Group>())?;
            Ok(Arc::new(r.get()?))
        }
    }
    impl Wire for FilterPlan {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(&self.filters)?;
            w.put(&self.zooms)?;
            w.put(&self.common)?;
            w.put(&self.dispatch)
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            let plan = Self {
                filters: r.get()?,
                zooms: r.get()?,
                common: r.get()?,
                dispatch: r.get()?,
                batch_inputs: Default::default(),
            };
            for g in core::iter::once(&plan.common)
                .chain(plan.dispatch.iter().flat_map(|(_, groups)| groups.values().map(Arc::as_ref)))
            {
                if g.indices.iter().any(|&i| i >= plan.filters.len()) {
                    return Err(Corrupt);
                }
                let mut end = 0;
                for (range, b) in &g.batches {
                    if range.start < end
                        || range.end > g.indices.len()
                        || range.end.checked_sub(range.start) != Some(b.len)
                    {
                        return Err(Corrupt);
                    }
                    end = range.end;
                }
            }
            Ok(plan)
        }
    }
}
