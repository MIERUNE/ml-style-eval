//! Batch evaluation for caller-selected properties. The plan borrows the layer
//! programs. A scan owns the bindings and result storage for one worker.
use super::{FilteredLayer, Layer, Layout, Paint};
use crate::{
    Dependencies as D, EvalCtx, PreparedBindings, PreparedExpression, PropValue, Properties, PropertyKeys, TagTable,
    Type, Value,
    hash::HashMap,
    plan::{FilterPlan, FilterScan},
};
use std::sync::{Arc, Weak};

/// A requested output. Use an array of these to mix layout and paint keys.
#[derive(Clone, Copy, Debug)]
pub enum Property {
    /// A layout property.
    Layout(Layout),
    /// A paint property.
    Paint(Paint),
}
impl From<Paint> for Property {
    fn from(k: Paint) -> Self {
        Self::Paint(k)
    }
}
impl From<Layout> for Property {
    fn from(k: Layout) -> Self {
        Self::Layout(k)
    }
}

impl Property {
    fn get(self, layer: &Layer) -> Option<&PropValue> {
        match self {
            Self::Paint(k) => layer.paint.get(k),
            Self::Layout(k) => layer.layout.get(k),
        }
    }
}

#[derive(Clone, Copy)]
enum Memo {
    None,
    Camera,
    Tag(usize),
}

/// An ordered selection of properties, possibly drawn from multiple layers.
/// Shared scalar programs are evaluated once per feature.
pub struct PropertyPlan<'a> {
    programs: Vec<(&'a PropValue, Memo)>,
    outputs: Vec<usize>,
    keys: HashMap<String, usize>,
}

impl Layer {
    /// Returns None if any requested key is unavailable for the layer.
    pub fn prepare_properties<K: Into<Property>>(&self, keys: impl IntoIterator<Item = K>) -> Option<PropertyPlan<'_>> {
        keys.into_iter().map(|k| k.into().get(self)).collect::<Option<Vec<_>>>().map(PropertyPlan::new)
    }
}

impl<'a> PropertyPlan<'a> {
    /// Compile a selection from properties that will share one evaluation context.
    pub fn new(properties: impl IntoIterator<Item = &'a PropValue>) -> Self {
        let mut shared = HashMap::default();
        let mut keys = HashMap::default();
        let mut programs = Vec::new();
        let mut outputs = Vec::new();
        for p in properties {
            let mut memo = Memo::None;
            // Array and object identity can be observable. Image callbacks must
            // run for every evaluation, even when the program is shared.
            if let Some(expr) = p.as_expression()
                && matches!(expr.expr.ty, Type::Number | Type::Boolean | Type::String | Type::Color)
                && !expr.dependencies().contains(D::AVAILABLE_IMAGES)
            {
                let next = programs.len();
                let index = *shared.entry(std::ptr::from_ref(expr)).or_insert(next);
                outputs.push(index);
                if index != next {
                    continue;
                }
                let deps = expr.dependencies();
                if D::ZOOM.contains(deps) {
                    memo = Memo::Camera;
                } else if (D::FEATURE_PROPERTIES | D::ZOOM).contains(deps)
                    && let PropertyKeys::Known(names) = p.property_keys()
                    && names.len() == 1
                {
                    let slot = keys.len();
                    memo = Memo::Tag(*keys.entry(names.into_iter().next().unwrap()).or_insert(slot));
                }
            } else {
                outputs.push(programs.len());
            }
            programs.push((p, memo));
        }
        Self { programs, outputs, keys }
    }

    /// Prepare the selected expressions for a zoom. Evaluation still uses
    /// the actual context zoom, bypassing result caches at other zooms.
    pub fn scan(&self, zoom: f64) -> PropertyScan<'_> {
        let programs = self.programs.iter().map(|(p, _)| p.as_expression().map(|e| e.prepare_zoom(zoom))).collect();
        PropertyScan {
            plan: self,
            zoom,
            programs,
            states: (0..self.programs.len()).map(|_| State::default()).collect(),
            table: Weak::new(),
            slots: Vec::new(),
            tags: vec![None; self.keys.len()],
            output: Vec::with_capacity(self.outputs.len()),
            touched: Vec::new(),
        }
    }
}

#[derive(Default)]
struct State {
    bindings: PreparedBindings,
    current: Option<Value>,
    camera: Option<Value>,
    // A bounded cache per single-attribute expression, keyed by MVT value ID.
    dictionary: HashMap<Option<u32>, Value>,
}

/// Reusable scratch space for a property selection.
pub struct PropertyScan<'a> {
    plan: &'a PropertyPlan<'a>,
    zoom: f64,
    programs: Vec<Option<PreparedExpression<'a>>>,
    states: Vec<State>,
    table: Weak<TagTable>,
    slots: Vec<Option<usize>>,
    tags: Vec<Option<u32>>,
    output: Vec<Value>,
    touched: Vec<usize>,
}

impl PropertyScan<'_> {
    fn bind(&mut self, ctx: &EvalCtx) -> bool {
        for i in self.touched.drain(..) {
            self.states[i].current = None;
        }
        if self.tags.is_empty() || ctx.globals.zoom.to_bits() != self.zoom.to_bits() {
            return false;
        }
        let Some(Properties::Tags(table, start, end)) = ctx.feature.map(|f| &f.properties) else { return false };
        let Some(pairs) = table.pairs(*start, *end) else { return false };
        if self.table.as_ptr() != Arc::as_ptr(table) {
            if table.keys.len() > 1024 {
                return false;
            }
            self.table = Arc::downgrade(table);
            self.slots.clear();
            self.slots.extend(table.keys.iter().map(|k| self.plan.keys.get(k.as_ref()).copied()));
            for state in &mut self.states {
                state.dictionary.clear();
            }
        }
        self.tags.fill(None);
        for &[k, v] in pairs {
            if let Some(&Some(slot)) = self.slots.get(k as usize)
                && (v as usize) < table.values.len()
            {
                self.tags[slot] = Some(v);
            }
        }
        true
    }

    fn row(&mut self, ctx: &EvalCtx, bound: bool, range: std::ops::Range<usize>) {
        self.output.clear();
        // Only a repeated program can reuse a result within this feature.
        let shared = self.plan.outputs.len() != self.plan.programs.len();
        for &i in &self.plan.outputs[range] {
            let state = &mut self.states[i];
            if shared && let Some(v) = &state.current {
                self.output.push(v.clone());
                continue;
            }
            let (p, memo) = self.plan.programs[i];
            let same_zoom = ctx.globals.zoom.to_bits() == self.zoom.to_bits();
            let eval = |bindings: &mut PreparedBindings| match &self.programs[i] {
                Some(expr) => expr.evaluate_with_defaults(ctx, Some(bindings)),
                None => p.evaluate(ctx),
            };
            let value = match memo {
                Memo::Camera if same_zoom => state.camera.get_or_insert_with(|| eval(&mut state.bindings)).clone(),
                Memo::Tag(slot) if bound => {
                    let key = self.tags[slot];
                    if let Some(value) = state.dictionary.get(&key) {
                        value.clone()
                    } else {
                        let value = eval(&mut state.bindings);
                        if state.dictionary.len() < 64 {
                            state.dictionary.insert(key, value.clone());
                        }
                        value
                    }
                }
                _ => eval(&mut state.bindings),
            };
            if shared {
                self.touched.push(i);
                state.current = Some(value.clone());
            }
            self.output.push(value);
        }
    }

    /// Return the values in request order, valid until the next call.
    pub fn evaluate(&mut self, ctx: &EvalCtx) -> &[Value] {
        let bound = self.bind(ctx);
        self.row(ctx, bound, 0..self.plan.outputs.len());
        &self.output
    }
}

/// A group of layers for the same feature stream. The caller selects source,
/// source-layer and display visibility. A group evaluates filters before paint.
pub struct LayerPlan<'a> {
    filters: FilterPlan,
    filter_count: usize,
    layers: Vec<(&'a Layer, Option<usize>)>,
    properties: PropertyPlan<'a>,
    keys: Vec<Property>,
}

impl<'a> LayerPlan<'a> {
    /// Build from [`super::StyleCompiler::compile_filtered`] results. Returns
    /// None if any layer lacks a requested key. Keys are shared by all layers.
    pub fn new<K: Into<Property>>(
        layers: impl IntoIterator<Item = &'a FilteredLayer>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Option<Self> {
        Self::build(layers.into_iter().map(|l| (l.layer(), Some(l))), keys, zoom)
    }

    /// Select existing layers from a [`super::Document`], including incremental
    /// revisions. This shares their original programs without recompiling paint.
    pub fn from_layers<K: Into<Property>>(
        layers: impl IntoIterator<Item = &'a Layer>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Option<Self> {
        Self::build(layers.into_iter().map(|l| (l, None)), keys, zoom)
    }

    fn build<K: Into<Property>>(
        layers: impl Iterator<Item = (&'a Layer, Option<&'a FilteredLayer>)>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Option<Self> {
        let keys = keys.into_iter().map(Into::into).collect::<Vec<_>>();
        let mut filters = Vec::new();
        let mut ids = HashMap::default();
        let mut rows = Vec::new();
        let mut properties = Vec::new();
        for (layer, filtered) in layers {
            let slot = layer.filter.as_ref().map(|f| {
                // Each layer must observe its own image lookup, even for a shared filter.
                if f.dependencies().contains(D::AVAILABLE_IMAGES) {
                    filters.push(f.clone());
                    return filters.len() - 1;
                }
                *ids.entry(Arc::as_ptr(f)).or_insert_with(|| {
                    filters.push(f.clone());
                    filters.len() - 1
                })
            });
            rows.push((layer, slot));
            for &key in &keys {
                properties.push(match (key, filtered) {
                    (Property::Paint(k), Some(filtered)) => filtered.specialized(k)?,
                    _ => key.get(layer)?,
                });
            }
        }
        Some(Self {
            filters: FilterPlan::compile(&filters, zoom),
            filter_count: filters.len(),
            layers: rows,
            properties: PropertyPlan::new(properties),
            keys,
        })
    }

    /// Start one independent scan per worker.
    pub fn scan(&self, zoom: f64) -> LayerScan<'_> {
        LayerScan {
            plan: self,
            filters: self.filters.scan(),
            matches: vec![false; self.filter_count],
            properties: self.properties.scan(zoom),
        }
    }
}

/// One worker's filter and output buffers.
pub struct LayerScan<'a> {
    plan: &'a LayerPlan<'a>,
    filters: FilterScan<'a>,
    matches: Vec<bool>,
    properties: PropertyScan<'a>,
}
impl LayerScan<'_> {
    /// Visit accepted layers in input order. Values are in request order.
    /// Filter and property evaluation use the same actual zoom.
    pub fn evaluate(&mut self, ctx: &EvalCtx, visit: impl FnMut(&Layer, &[Value])) {
        self.evaluate_at_filter_zoom(ctx, ctx.globals.zoom, visit);
    }

    /// Evaluate filters at a tile zoom and properties at the context's display zoom.
    /// For repeated calls, pass the tile zoom to [LayerPlan::new] and the display
    /// zoom to [LayerPlan::scan] to prepare both sets of expressions.
    pub fn evaluate_at_filter_zoom(
        &mut self,
        ctx: &EvalCtx,
        filter_zoom: f64,
        mut visit: impl FnMut(&Layer, &[Value]),
    ) {
        if filter_zoom.to_bits() == ctx.globals.zoom.to_bits() {
            self.filters.evaluate(ctx, &mut self.matches);
        } else {
            let tile = EvalCtx { globals: crate::Globals { zoom: filter_zoom, ..ctx.globals.clone() }, ..*ctx };
            self.filters.evaluate(&tile, &mut self.matches);
        }
        let width = self.plan.keys.len();
        let mut bound = None;
        for (row, &(layer, slot)) in self.plan.layers.iter().enumerate() {
            if slot.is_some_and(|i| !self.matches[i]) {
                continue;
            }
            if filter_zoom.is_finite() && ctx.globals.zoom.is_finite() {
                let ready = *bound.get_or_insert_with(|| self.properties.bind(ctx));
                self.properties.row(ctx, ready, row * width..(row + 1) * width);
            } else {
                self.properties.output.clear();
                self.properties.output.extend(self.plan.keys.iter().map(|key| key.get(layer).unwrap().evaluate(ctx)));
            }
            visit(layer, &self.properties.output);
        }
    }
}
