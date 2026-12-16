//! Batch evaluation for caller-selected properties. The plan shares compiled
//! programs. A scan owns the bindings and result storage for one worker.
mod grouped;
mod tiles;

use super::{FilteredLayer, Key, Layer, Layout, Paint};
use crate::{
    Dependencies as D, EvalCtx, Feature, PreparedBindings, PreparedExpression, PropValue, Properties, PropertyKeys,
    TagTable, Type, Value,
    hash::HashMap,
    plan::{FilterPlan, FilterScan},
};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

/// A requested output. Use an array of these to mix layout and paint keys.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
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

#[derive(Clone, Copy)]
enum Output {
    Direct(usize),
    Expression(usize),
}

struct Program {
    expr: Arc<crate::Expression>,
    memo: Memo,
    // Only repeated scalar outputs need storage across rows of a feature.
    shared: Option<usize>,
}

/// An ordered selection of properties, possibly drawn from multiple layers.
/// The plan owns the selection and shares compiled expressions with the source
/// properties. It can outlive the document. Shared scalar programs run once per feature.
pub struct PropertyPlan {
    direct: Vec<PropValue>,
    programs: Vec<Program>,
    outputs: Vec<Output>,
    shared_count: usize,
    keys: HashMap<String, usize>,
}

impl Layer {
    /// Returns None if any requested key is unavailable for the layer.
    pub fn prepare_properties<K: Into<Property>>(&self, keys: impl IntoIterator<Item = K>) -> Option<PropertyPlan> {
        keys.into_iter().map(|k| k.into().get(self)).collect::<Option<Vec<_>>>().map(PropertyPlan::new)
    }
}

impl PropertyPlan {
    /// Compile a selection from properties that will share one evaluation context.
    pub fn new<'a>(properties: impl IntoIterator<Item = &'a PropValue>) -> Self {
        let mut shared = HashMap::default();
        let mut keys = HashMap::default();
        let mut direct = Vec::new();
        let mut programs: Vec<Program> = Vec::new();
        let mut shared_count = 0;
        let mut outputs = Vec::new();
        for p in properties {
            let crate::property::PropertyRepr::Expr(expr) = &p.0 else {
                outputs.push(Output::Direct(direct.len()));
                direct.push(p.clone());
                continue;
            };
            let mut memo = Memo::None;
            // Array and object identity can be observable. Image callbacks must
            // run for every evaluation, even when the program is shared.
            if matches!(expr.expr.ty, Type::Number | Type::Boolean | Type::String | Type::Color)
                && !expr.dependencies().contains(D::AVAILABLE_IMAGES)
            {
                let next = programs.len();
                let index = *shared.entry(Arc::as_ptr(expr)).or_insert(next);
                if index != next {
                    if programs[index].shared.is_none() {
                        programs[index].shared = Some(shared_count);
                        shared_count += 1;
                    }
                    outputs.push(Output::Expression(index));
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
            }
            outputs.push(Output::Expression(programs.len()));
            programs.push(Program { expr: expr.clone(), memo, shared: None });
        }
        Self { direct, programs, outputs, keys, shared_count }
    }

    /// Number of values returned per feature, including repeated selections.
    pub fn output_count(&self) -> usize {
        self.outputs.len()
    }

    /// Prepare the selected expressions for a zoom. Evaluation still uses
    /// the actual context zoom, bypassing result caches at other zooms.
    pub fn scan(&self, zoom: f64) -> PropertyScan<'_> {
        self.scan_with_width(zoom, self.outputs.len())
    }

    fn scan_with_width(&self, zoom: f64, width: usize) -> PropertyScan<'_> {
        let programs = self.programs.iter().map(|p| p.expr.prepare_zoom(zoom)).collect();
        PropertyScan {
            plan: self,
            zoom,
            programs,
            states: (0..self.programs.len()).map(|_| State::default()).collect(),
            table: Weak::new(),
            slots: Vec::new(),
            tags: vec![None; self.keys.len()],
            output: Vec::with_capacity(width),
            shared: vec![None; self.shared_count],
            touched: Vec::new(),
        }
    }
}

#[derive(Default)]
struct State {
    bindings: PreparedBindings,
    camera: Option<Value>,
    // A bounded cache per single-attribute expression, keyed by MVT value ID.
    dictionary: HashMap<Option<u32>, Value>,
}

/// Reusable scratch space for a property selection.
pub struct PropertyScan<'a> {
    plan: &'a PropertyPlan,
    zoom: f64,
    programs: Vec<PreparedExpression<'a>>,
    states: Vec<State>,
    table: Weak<TagTable>,
    slots: Vec<Option<usize>>,
    tags: Vec<Option<u32>>,
    output: Vec<Value>,
    shared: Vec<Option<Value>>,
    touched: Vec<usize>,
}

impl PropertyScan<'_> {
    fn bind(&mut self, ctx: &EvalCtx) -> bool {
        for i in self.touched.drain(..) {
            self.shared[i] = None;
        }
        if self.tags.is_empty() || ctx.globals.zoom.to_bits() != self.zoom.to_bits() {
            return false;
        }
        let Some(Properties::Tags(crate::TagRange { table, start, end })) = ctx.feature.map(|f| &f.properties) else {
            return false;
        };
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

    fn row(&mut self, ctx: &EvalCtx, bound: bool, range: core::ops::Range<usize>) {
        self.output.clear();
        let same_zoom = ctx.globals.zoom.to_bits() == self.zoom.to_bits();
        for &output in &self.plan.outputs[range] {
            let i = match output {
                Output::Direct(id) => {
                    self.output.push(self.plan.direct[id].evaluate(ctx));
                    continue;
                }
                Output::Expression(i) => i,
            };
            let program = &self.plan.programs[i];
            if let Some(slot) = program.shared
                && let Some(v) = &self.shared[slot]
            {
                self.output.push(v.clone());
                continue;
            }
            let state = &mut self.states[i];
            let eval = |bindings: &mut PreparedBindings| self.programs[i].evaluate_with_defaults(ctx, Some(bindings));
            let value = match program.memo {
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
            if let Some(slot) = program.shared {
                self.touched.push(slot);
                self.shared[slot] = Some(value.clone());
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

fn visit_hits(matches: &[bool], mut visit: impl FnMut(usize)) {
    // Each matching byte has exactly one bit set. Skip eight misses at once.
    let (chunks, tail) = matches.as_chunks::<8>();
    for (i, chunk) in chunks.iter().enumerate() {
        let mut bits = u64::from_le_bytes(chunk.map(u8::from));
        while bits != 0 {
            visit(i * 8 + bits.trailing_zeros() as usize / 8);
            bits &= bits - 1;
        }
    }
    for (i, &hit) in tail.iter().enumerate() {
        if hit {
            visit(chunks.len() * 8 + i);
        }
    }
}

// Small groups can test slots directly. For wide groups invert the mapping once:
// one filter may select several non-adjacent layers, interleaved with unfiltered ones.
enum LayerSelection {
    Direct(Vec<Option<usize>>),
    Indexed { always: Vec<u64>, starts: Vec<usize>, layers: Vec<usize> },
}

impl LayerSelection {
    fn new(slots: Vec<Option<usize>>, filters: usize) -> Self {
        if filters < 16 {
            return Self::Direct(slots);
        }
        let mut always = vec![0; slots.len().div_ceil(64)];
        let mut starts = vec![0; filters + 1];
        for (row, slot) in slots.iter().enumerate() {
            if let Some(i) = slot {
                starts[*i] += 1;
            } else {
                always[row / 64] |= 1 << (row % 64);
            }
        }
        // Turn counts into exclusive ends, then fill backwards to leave start offsets.
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut layers = vec![0; starts[filters]];
        for (row, slot) in slots.into_iter().enumerate() {
            if let Some(i) = slot {
                starts[i] -= 1;
                layers[starts[i]] = row;
            }
        }
        Self::Indexed { always, starts, layers }
    }

    fn visit(&self, matches: &[bool], accepted: &mut Vec<u64>, mut visit: impl FnMut(usize)) {
        let (always, starts, layers) = match self {
            Self::Indexed { always, starts, layers } => (always, starts, layers),
            Self::Direct(slots) => {
                for (row, &slot) in slots.iter().enumerate() {
                    if slot.is_none_or(|i| matches[i]) {
                        visit(row);
                    }
                }
                return;
            }
        };
        accepted.clone_from(always);
        let mark = |slot: usize| {
            for &row in &layers[starts[slot]..starts[slot + 1]] {
                accepted[row / 64] |= 1 << (row % 64);
            }
        };
        visit_hits(matches, mark);
        for (i, &word) in accepted.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                visit(i * 64 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
    }
}

/// A requested output is unavailable on a layer in a [LayerPlan].
#[derive(Debug)]
#[non_exhaustive]
pub struct LayerPlanError {
    /// Zero-based index in the input to the constructor.
    pub layer_index: usize,
    /// ID of the layer that lacks the property.
    pub layer_id: String,
    /// Requested paint or layout key.
    pub property: Property,
}

impl core::fmt::Display for LayerPlanError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let name = match self.property {
            Property::Paint(key) => key.name(),
            Property::Layout(key) => key.name(),
        };
        write!(f, "layer {} ({:?}) does not support {name}", self.layer_index, self.layer_id)
    }
}

impl core::error::Error for LayerPlanError {}

/// A group of layers for the same feature stream. The caller selects source,
/// source-layer and display visibility. A group evaluates filters before paint.
/// The plan retains the selected programs and can outlive the source layers.
/// Keep the input order to associate each match with your own layer data.
pub struct LayerPlan {
    group_keys: Option<grouped::GroupKeys>,
    filters: FilterPlan,
    selection: LayerSelection,
    properties: PropertyPlan,
    width: usize,
    // Filter-based simplifications require finite zooms. Store originals only
    // for the outputs where specialization actually replaced the program.
    originals: HashMap<usize, PropValue>,
}

impl LayerPlan {
    /// Build from [`super::StyleCompiler::compile_filtered`] results. Keys are shared by all layers.
    /// `zoom` prepares the filter plan. To fix the evaluation zoom for filters,
    /// use [LayerScan::with_filter_zoom].
    ///
    /// # Errors
    /// Returns the first unavailable property in layer order, then key order.
    pub fn new<'a, K: Into<Property>>(
        layers: impl IntoIterator<Item = &'a FilteredLayer>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Result<Self, LayerPlanError> {
        Self::build(layers.into_iter().map(|l| (l.layer(), Some(l))), keys, zoom)
    }

    /// Select existing layers from a [`super::Document`], including incremental
    /// revisions. This shares their original programs without recompiling paint.
    /// As in [Self::new], `zoom` prepares filters without fixing their evaluation zoom.
    ///
    /// # Errors
    /// Returns the first unavailable property in layer order, then key order.
    pub fn from_layers<'a, K: Into<Property>>(
        layers: impl IntoIterator<Item = &'a Layer>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Result<Self, LayerPlanError> {
        Self::build(layers.into_iter().map(|l| (l, None)), keys, zoom)
    }

    fn build<'a, K: Into<Property>>(
        layers: impl Iterator<Item = (&'a Layer, Option<&'a FilteredLayer>)>,
        keys: impl IntoIterator<Item = K>,
        zoom: f64,
    ) -> Result<Self, LayerPlanError> {
        let keys = keys.into_iter().map(Into::into).collect::<Vec<_>>();
        let mut filters = Vec::new();
        let mut ids = HashMap::default();
        let mut slots = Vec::new();
        let mut originals = HashMap::default();
        let mut properties = Vec::new();
        for (layer_index, (layer, filtered)) in layers.enumerate() {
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
            slots.push(slot);
            for &key in &keys {
                let unavailable = || LayerPlanError { layer_index, layer_id: layer.id().into(), property: key };
                let original = key.get(layer).ok_or_else(unavailable)?;
                let selected = match (key, filtered) {
                    (Property::Paint(k), Some(filtered)) => filtered.specialized(k).ok_or_else(unavailable)?,
                    _ => original,
                };
                if !core::ptr::eq(selected, original) {
                    originals.insert(properties.len(), original.clone());
                }
                properties.push(selected);
            }
        }
        let properties = PropertyPlan::new(properties);
        Ok(Self {
            group_keys: grouped::GroupKeys::collect(slots.len(), &keys, &filters, &properties),
            filters: FilterPlan::compile(&filters, zoom),
            selection: LayerSelection::new(slots, filters.len()),
            originals,
            properties,
            width: keys.len(),
        })
    }

    /// Prepare properties for the expected display zoom. Each worker needs its own scan.
    /// Both filters and properties follow the context zoom by default.
    pub fn scan(&self, zoom: f64) -> LayerScan<'_> {
        LayerScan {
            plan: self,
            tiles: tiles::TileCache::new(256 * 1024),
            filter_zoom: None,
            filters: self.filters.scan(),
            matches: vec![false; self.filters.filter_count()],
            accepted: Vec::new(),
            properties: self.properties.scan_with_width(zoom, self.width),
        }
    }
}

/// One worker's filter and output buffers.
pub struct LayerScan<'a> {
    plan: &'a LayerPlan,
    tiles: tiles::TileCache,
    filter_zoom: Option<f64>,
    filters: FilterScan<'a>,
    matches: Vec<bool>,
    accepted: Vec<u64>,
    properties: PropertyScan<'a>,
}
impl LayerScan<'_> {
    /// Set the per-scan byte budget for line paint reused across calls to
    /// [Self::evaluate_many]. Defaults to 256 KiB. Zero disables cross-tile
    /// reuse without affecting reuse within a call.
    ///
    /// This clears previous entries. Storage grows on demand. The budget covers
    /// retained table, key and result allocations, excluding allocator overhead
    /// and temporary working memory.
    #[must_use]
    pub fn with_cache_budget(mut self, bytes: usize) -> Self {
        self.tiles = tiles::TileCache::new(bytes);
        self
    }

    /// Evaluate filters at a fixed tile zoom while properties follow the context's
    /// display zoom. This applies to both [Self::evaluate] and [Self::evaluate_many].
    /// For best reuse, prepare [LayerPlan::new] at the same tile zoom.
    #[must_use]
    pub fn with_filter_zoom(mut self, zoom: f64) -> Self {
        self.filter_zoom = Some(zoom);
        self
    }

    /// Visit accepted layers in input order. The callback receives the zero-based
    /// index in the plan's input (including rejected layers) and values in request order.
    pub fn evaluate(&mut self, ctx: &EvalCtx, visit: impl FnMut(usize, &[Value])) {
        let filter_zoom = self.filter_zoom.unwrap_or(ctx.globals.zoom);
        self.matches.truncate(self.plan.filters.filter_count());
        if filter_zoom.to_bits() == ctx.globals.zoom.to_bits() {
            self.filters.evaluate(ctx, &mut self.matches);
        } else {
            let tile = EvalCtx { globals: crate::Globals { zoom: filter_zoom, ..ctx.globals.clone() }, ..*ctx };
            self.filters.evaluate(&tile, &mut self.matches);
        }
        self.plan.visit(&mut self.properties, &mut self.accepted, &self.matches, ctx, filter_zoom, visit);
    }

    /// Visit matching layers in feature order, then plan order. The callback receives
    /// the feature index, layer index and values in requested property order.
    /// For line paint, features may reuse matching layers and values when all
    /// relevant inputs agree. See [Self::with_cache_budget] for cross-tile reuse.
    /// The slice replaces the context's feature. Bulk evaluation ignores feature state.
    /// For per-feature state use [Self::evaluate] with [EvalCtx::set_feature_with_state].
    ///
    /// # Panics
    /// With debug assertions enabled, panics if the context still has feature state.
    /// Clear it with `ctx.set_feature_state(None)` before a bulk call.
    pub fn evaluate_many(
        &mut self,
        ctx: &EvalCtx,
        features: &[Feature],
        mut visit: impl FnMut(usize, usize, &[Value]),
    ) {
        debug_assert!(
            ctx.feature_state().is_none(),
            "LayerScan::evaluate_many ignores feature state. Clear it with ctx.set_feature_state(None) or use evaluate"
        );
        let filter_zoom = self.filter_zoom.unwrap_or(ctx.globals.zoom);
        let width = self.plan.filters.filter_count();
        let mut local = EvalCtx { globals: ctx.globals.clone(), feature: None, feature_state: None, ..*ctx };
        // A lookup can observe the order of filter, property and visitor calls.
        if width == 0 || ctx.image_lookup.is_some() {
            for (i, feature) in features.iter().enumerate() {
                local.set_feature(feature);
                self.evaluate(&local, |layer, row| visit(i, layer, row));
            }
            return;
        }
        let mut offset = self.grouped_prefix(&mut local, features, &mut visit);
        if offset == features.len() {
            return;
        }
        // A row of misses still produces output if any layer is unfiltered.
        let filtered =
            matches!(&self.plan.selection, LayerSelection::Direct(slots) if slots.iter().all(Option::is_some));
        let tile =
            EvalCtx { globals: crate::Globals { zoom: filter_zoom, ..ctx.globals.clone() }, feature: None, ..*ctx };
        let mut apply = |i: usize, matches: &[bool]| {
            local.set_feature(&features[i]);
            self.plan.visit(&mut self.properties, &mut self.accepted, matches, &local, filter_zoom, |layer, row| {
                visit(i, layer, row)
            });
        };
        if filtered && offset == 0 {
            offset = self.filters.visit_matching_prefix(&tile, features, &mut apply);
        }
        // Reuse the single-feature buffer. Bound the matrix to 32 KiB or one wider row.
        let rows = (32 * 1024 / width).max(1);
        for batch in features[offset..].chunks(rows) {
            self.matches.resize(batch.len() * width, false);
            self.filters.evaluate_many(&tile, batch, &mut self.matches);
            if filtered && width == 1 {
                visit_hits(&self.matches, |i| apply(offset + i, &[true]));
            } else {
                for (i, row) in self.matches.chunks_exact(width).enumerate() {
                    if filtered && matches!(row, [false, false] | [false, false, false] | [false, false, false, false])
                    {
                        continue;
                    }
                    apply(offset + i, row);
                }
            }
            offset += batch.len();
        }
    }
}

impl LayerPlan {
    fn visit(
        &self,
        properties: &mut PropertyScan<'_>,
        accepted: &mut Vec<u64>,
        matches: &[bool],
        ctx: &EvalCtx,
        filter_zoom: f64,
        mut visit: impl FnMut(usize, &[Value]),
    ) {
        let width = self.width;
        let mut bound = None;
        self.selection.visit(matches, accepted, |row| {
            if filter_zoom.is_finite() && ctx.globals.zoom.is_finite() {
                let ready = *bound.get_or_insert_with(|| properties.bind(ctx));
                properties.row(ctx, ready, row * width..(row + 1) * width);
            } else {
                properties.output.clear();
                properties.output.extend((row * width..(row + 1) * width).map(|i| {
                    if let Some(original) = self.originals.get(&i) {
                        return original.evaluate(ctx);
                    }
                    match self.properties.outputs[i] {
                        Output::Direct(id) => self.properties.direct[id].evaluate(ctx),
                        Output::Expression(id) => self.properties.programs[id].expr.evaluate(ctx),
                    }
                }));
            }
            visit(row, &properties.output);
        });
    }
}

#[test]
fn scan_allocates_only_for_expressions_and_reuses_only_repeated_scalars() {
    use serde_json::json;
    let doc = super::Document::parse_lenient(json!({"layers":[
        {"id":"a","type":"line","filter":["has","a"],"paint":{
            "line-width":["number",["get","w"],1],"line-offset":["number",["get","d"],0]}},
        {"id":"b","type":"line","paint":{"line-width":["number",["get","w"],1]}}
    ]}));
    let keys = [Paint::LineWidth, Paint::LineBlur, Paint::LineOffset];
    let plan = LayerPlan::from_layers(doc.layers(), keys, 3.).unwrap();
    let mut scan = plan.scan(3.);
    assert_eq!(scan.properties.states.len(), 2);
    assert_eq!(scan.properties.shared.len(), 1);
    for (w, first) in [(2., true), (4., false), (6., true)] {
        let mut props = crate::Object::from_iter([("w".into(), Value::Number(w)), ("d".into(), Value::Number(3.))]);
        if first {
            props.insert("a".into(), Value::Bool(true));
        }
        let feature = crate::Feature::new(Properties::Object(Arc::new(props)));
        let mut rows = Vec::new();
        scan.evaluate(&EvalCtx::at_zoom(3.).with_feature(&feature), |i, values| {
            rows.push(i);
            assert_eq!(values[0].as_f64(), Some(w));
            assert_eq!(values[1].as_f64(), Some(0.));
            assert_eq!(values[2].as_f64(), Some(if i == 0 { 3. } else { 0. }));
        });
        assert_eq!(rows, if first { vec![0, 1] } else { vec![1] });
        assert_eq!(scan.properties.touched.len(), 1);
    }
}
