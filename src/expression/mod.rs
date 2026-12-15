//! Expression nodes, feature inputs and the tree evaluator.

mod bindings;
mod coercion;
mod interpolation;
mod lookup;
mod sequence;
pub(crate) use coercion::{convert_property_array, rgba as rgba_value, valid_projection};
use interpolation::lower_stop_index;
pub use interpolation::{ColorRamp, ColorStops, InterpolateNode, Interpolation};
pub(crate) use interpolation::{lerp_number, lerp_padding};
pub use lookup::Cases;
pub(crate) use lookup::{LiteralIndex, MAX_INLINE_ITEMS, number_case};

use super::geometry;
use super::intl::{self, Collator};
use super::types::{Type, is_subtype};
use super::value::*;
use std::borrow::Cow;
use std::sync::Arc;

/// An error produced while evaluating a compiled expression.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RuntimeError {
    /// Description of the failed operation.
    pub message: String,
    /// Argument indices from the expression root to the failure. The root itself uses an empty path.
    pub path: String,
}

pub type EvalResult = Result<Value, RuntimeError>;

/// Maximum UTF-8 bytes in a string built by `concat`, `join` or `to-string`.
pub const MAX_BUILT_STRING: usize = 1 << 16;
/// Maximum number of strings returned by a single `split`.
pub const MAX_SPLIT_PARTS: usize = 1 << 16;
/// Budget for the estimated size of simultaneously cached `let` values.
pub const MAX_BOUND_BYTES: usize = 1 << 24;

// Size limits are powers of two. Show them in the unit they were chosen in.
fn size_text(bytes: usize) -> String {
    match bytes {
        b if b % (1 << 20) == 0 => format!("{} MiB", b >> 20),
        b if b % (1 << 10) == 0 => format!("{} KiB", b >> 10),
        b => format!("{b} bytes"),
    }
}

#[cold]
pub(crate) fn built_too_long(operator: &str, key: &str) -> RuntimeError {
    let limit = size_text(MAX_BUILT_STRING);
    runtime_error(
        format!(
            "\"{operator}\" would build a string longer than ml-style-eval's {limit} limit. Use shorter input strings."
        ),
        key,
    )
}

#[cold]
pub(crate) fn split_too_many(key: &str) -> RuntimeError {
    runtime_error(
        format!(
            "\"split\" would return more than ml-style-eval's limit of {MAX_SPLIT_PARTS} parts. \
             Split a shorter string or use a separator that occurs less often."
        ),
        key,
    )
}

#[cold]
pub(crate) fn bound_too_large(name: &str, key: &str) -> RuntimeError {
    let limit = size_text(MAX_BOUND_BYTES);
    runtime_error(
        format!(
            "The values bound by \"let\" exceed ml-style-eval's {limit} limit while evaluating \"{name}\". \
             Reduce the size of intermediate strings or arrays."
        ),
        key,
    )
}

#[cold]
pub(crate) fn runtime_error(message: impl Into<String>, path: &str) -> RuntimeError {
    RuntimeError { message: message.into(), path: path.into() }
}

/// Tile containing the input geometry, before overscaling or world wrapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalTileId {
    /// Canonical zoom level.
    pub z: u8,
    /// Tile column counted from the west.
    pub x: u32,
    /// Tile row counted from the north.
    pub y: u32,
}

/// Camera and operator inputs. Start from [`Globals::at_zoom`] and chain the `with_` methods.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
#[must_use]
pub struct Globals {
    /// Defaults to zoom 0. Pass `f64::NAN` to represent an unspecified zoom.
    pub zoom: f64,
    /// Camera pitch in degrees for symbol filters. Defaults to zero.
    pub pitch: f64,
    /// Camera bearing in degrees for symbol filters. Defaults to zero.
    pub bearing: f64,
    /// Input to `heatmap-density`.
    pub heatmap_density: Option<f64>,
    /// Input to `elevation`.
    pub elevation: Option<f64>,
    /// Fraction along the line for `line-progress`.
    pub line_progress: Option<f64>,
    /// Running result read by `accumulated`.
    pub accumulated: Option<Value>,
    /// Overrides for expressions compiled with dynamic global state.
    pub global_state: Option<crate::GlobalState>,
    pub(crate) state_defaults: Option<Arc<Object>>,
}

/// The geometry type of a feature, numbered as in the Mapbox Vector Tile specification.
/// `geometry-type` and legacy `$type` filters read it by name. GeoJSON multi-part
/// geometries use the type of their parts, as in tiled GeoJSON sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GeometryType {
    /// Unspecified geometry in a vector tile.
    Unknown = 0,
    /// A point or collection of points.
    Point = 1,
    /// One or more lines.
    LineString = 2,
    /// One or more polygons.
    Polygon = 3,
}

impl GeometryType {
    /// Read a vector tile geometry type. Codes outside the specification return None.
    pub fn from_mvt(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::Unknown),
            1 => Some(Self::Point),
            2 => Some(Self::LineString),
            3 => Some(Self::Polygon),
            _ => None,
        }
    }

    /// The name returned by `geometry-type`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Point => "Point",
            Self::LineString => "LineString",
            Self::Polygon => "Polygon",
        }
    }
}

impl std::fmt::Display for GeometryType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A feature to evaluate. Start from [`Feature::new`] and chain the `with_` methods.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
#[must_use]
pub struct Feature {
    /// Identifier returned by the `id` expression.
    pub id: Option<Value>,
    /// Without a geometry type, `geometry-type` returns null.
    pub geometry_type: Option<GeometryType>,
    /// Attributes exposed to property lookups.
    pub properties: Properties,
    /// Tile coordinates in an extent of 8192. Use [`Feature::with_tile_geometry`]
    /// to supply coordinates in the source layer's extent.
    pub(crate) geometry: Option<Vec<Vec<[f64; 2]>>>,
    pub(crate) geometry_tile: Option<CanonicalTileId>,
}

/// Feature attributes stored in an object or as pairs of indices into a shared tile dictionary.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Properties {
    /// A shared dictionary of feature attributes.
    Object(Arc<Object>),
    /// Use a half-open range in the shared tag buffer. Reversed or out-of-bounds
    /// ranges expose no properties. A trailing index without a value is ignored.
    Tags(Arc<TagTable>, u32, u32),
}

/// Shared dictionary and flat tag storage for an MVT layer.
#[derive(Debug, Default)]
pub struct TagTable {
    pub(crate) keys: Vec<Arc<str>>,
    pub(crate) values: Vec<Value>,
    pub(crate) tags: Vec<u32>,
}

impl TagTable {
    /// Take ownership of an MVT dictionary and its flat key/value index pairs.
    /// Indices and feature ranges are checked when attributes are read.
    pub fn new(keys: Vec<Arc<str>>, values: Vec<Value>, tags: Vec<u32>) -> Self {
        Self { keys, values, tags }
    }

    /// Property names in dictionary order.
    pub fn keys(&self) -> &[Arc<str>] {
        &self.keys
    }

    /// Property values in dictionary order.
    pub fn values(&self) -> &[Value] {
        &self.values
    }

    /// Flat key/value indices addressed by the ranges in [Properties::Tags].
    pub fn tags(&self) -> &[u32] {
        &self.tags
    }

    #[inline]
    pub(crate) fn pairs(&self, start: u32, end: u32) -> Option<&[[u32; 2]]> {
        let range = self.tags.get(start as usize..end as usize)?;
        Some(range.as_chunks::<2>().0)
    }
}

impl Feature {
    /// Create a feature from object or tile properties.
    pub fn new(properties: Properties) -> Self {
        Self { properties, ..Self::default() }
    }

    /// Set the feature identifier.
    pub fn with_id(mut self, id: Value) -> Self {
        self.id = Some(id);
        self
    }

    /// Set the type used by `geometry-type` expressions and legacy `$type` filters.
    /// This leaves the coordinates unchanged. Supply them separately with [Self::with_geometry].
    pub fn with_geometry_type(mut self, geometry_type: GeometryType) -> Self {
        self.geometry_type = Some(geometry_type);
        self
    }

    /// Coordinates in an extent of 8192, grouped by point, line or ring.
    pub fn geometry(&self) -> Option<&[Vec<[f64; 2]>]> {
        self.geometry.as_deref()
    }

    /// Tile bound to the coordinates by the GeoJSON or tile input builder.
    pub fn geometry_tile(&self) -> Option<CanonicalTileId> {
        self.geometry_tile
    }

    /// Set points, lines or rings already expressed in an extent of 8192.
    /// This clears any bound tile and uses [EvalCtx::with_canonical] for spatial operators.
    pub fn with_geometry(mut self, geometry: Vec<Vec<[f64; 2]>>) -> Self {
        self.geometry = Some(geometry);
        self.geometry_tile = None;
        self
    }

    /// Set tile coordinates in the source layer's extent. Convert in place once,
    /// without rounding fractional coordinates or clipping buffered geometry.
    /// The supplied tile takes precedence over the evaluation context.
    pub fn with_tile_geometry(
        self,
        mut geometry: Vec<Vec<[f64; 2]>>,
        extent: std::num::NonZeroU32,
        tile: CanonicalTileId,
    ) -> Self {
        let scale = geometry::EXTENT / f64::from(extent.get());
        if scale != 1.0 {
            for [x, y] in geometry.iter_mut().flatten() {
                *x *= scale;
                *y *= scale;
            }
        }
        self.with_projected_geometry(geometry, tile)
    }

    pub(crate) fn with_projected_geometry(mut self, geometry: Vec<Vec<[f64; 2]>>, tile: CanonicalTileId) -> Self {
        self.geometry = Some(geometry);
        self.geometry_tile = Some(tile);
        self
    }
}

impl Globals {
    pub(crate) fn lookup_state<'a>(&'a self, key: &str, defaults: Option<&'a Object>) -> &'a Value {
        self.global_state
            .as_ref()
            .and_then(|s| s.values().get(key))
            .or_else(|| defaults.and_then(|s| s.get(key)))
            .unwrap_or(&Value::Null)
    }

    /// Use the supplied camera zoom and defaults for the other inputs.
    pub fn at_zoom(zoom: f64) -> Self {
        Self { zoom, ..Self::default() }
    }

    /// Set overrides for dynamic global state.
    pub fn with_global_state(mut self, state: crate::GlobalState) -> Self {
        self.global_state = Some(state);
        self
    }

    /// Camera pitch in degrees for symbol filters.
    pub fn with_pitch(mut self, pitch: f64) -> Self {
        self.pitch = pitch;
        self
    }

    /// Camera bearing in degrees for symbol filters.
    pub fn with_bearing(mut self, bearing: f64) -> Self {
        self.bearing = bearing;
        self
    }

    /// Set the density at the current heatmap sample.
    pub fn with_heatmap_density(mut self, density: f64) -> Self {
        self.heatmap_density = Some(density);
        self
    }

    /// Set the elevation at the current sample.
    pub fn with_elevation(mut self, elevation: f64) -> Self {
        self.elevation = Some(elevation);
        self
    }

    /// Set the fraction along the current line.
    pub fn with_line_progress(mut self, progress: f64) -> Self {
        self.line_progress = Some(progress);
        self
    }

    /// Set the running result of a cluster reduction.
    pub fn with_accumulated(mut self, value: Value) -> Self {
        self.accumulated = Some(value);
        self
    }
}

impl Default for Properties {
    fn default() -> Self {
        Properties::Object(Arc::default())
    }
}

impl Properties {
    /// Look up a value. For tags, the final valid pair wins and invalid dictionary indices are ignored.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Properties::Object(o) => o.get(key),
            Properties::Tags(table, start, end) => table.pairs(*start, *end)?.iter().rev().find_map(|&[k, v]| {
                let name = table.keys.get(k as usize)?;
                if name.as_ref() == key { table.values.get(v as usize) } else { None }
            }),
        }
    }

    /// Test whether the property exists, including a property with a null value.
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Share the object or materialize the selected tags into a dictionary.
    pub fn to_object(&self) -> Arc<Object> {
        match self {
            Properties::Object(o) => o.clone(),
            Properties::Tags(table, start, end) => {
                let pairs = table.pairs(*start, *end).unwrap_or_default();
                let capacity = pairs.len().min(table.keys.len());
                let mut object = Object::with_capacity(capacity);
                for &[k, v] in pairs {
                    if let (Some(key), Some(value)) = (table.keys.get(k as usize), table.values.get(v as usize)) {
                        object.insert(key.clone(), value.clone());
                    }
                }
                Arc::new(object)
            }
        }
    }
}

/// Inputs for one evaluation. Build it once with [`EvalCtx::at_zoom`] and the `with_`
/// methods, then reuse it across features with [`EvalCtx::set_feature`].
#[derive(Default)]
#[non_exhaustive]
#[must_use]
pub struct EvalCtx<'a> {
    /// Inputs independent of the current feature.
    pub globals: Globals,
    pub(crate) feature: Option<&'a Feature>,
    pub(crate) feature_state: Option<&'a Object>,
    /// Tile used to locate feature geometry for spatial expressions.
    pub canonical: Option<CanonicalTileId>,
    /// Image names used when no lookup callback is supplied.
    pub available_images: Option<&'a [String]>,
    /// Query an existing sprite dictionary. Takes precedence over `available_images`.
    pub image_lookup: Option<&'a dyn Fn(&str) -> bool>,
}

impl<'a> EvalCtx<'a> {
    /// Start at zoom 0 with one feature. Use [`Self::at_zoom`] and [`Self::with_feature`] for other zooms.
    pub fn new(feature: &'a Feature) -> Self {
        Self::default().with_feature(feature)
    }

    /// Use the supplied camera zoom and defaults for the other inputs.
    pub fn at_zoom(zoom: f64) -> Self {
        Self::with_globals(Globals::at_zoom(zoom))
    }

    /// Start with the given global inputs and no feature.
    pub fn with_globals(globals: Globals) -> Self {
        Self { globals, ..Self::default() }
    }

    /// The current feature, if any.
    pub fn feature(&self) -> Option<&'a Feature> {
        self.feature
    }

    /// State supplied for the current evaluation.
    pub fn feature_state(&self) -> Option<&'a Object> {
        self.feature_state
    }

    /// Select a feature and clear the previous feature state. Pass `None` to clear both.
    pub fn set_feature(&mut self, feature: impl Into<Option<&'a Feature>>) {
        self.feature = feature.into();
        self.feature_state = None;
    }

    /// Set the current feature's state, or clear it with `None`.
    pub fn set_feature_state(&mut self, state: impl Into<Option<&'a Object>>) {
        self.feature_state = state.into();
    }

    /// Replace both inputs together when iterating over features with individual state.
    pub fn set_feature_with_state(&mut self, feature: &'a Feature, state: &'a Object) {
        self.feature = Some(feature);
        self.feature_state = Some(state);
    }

    /// Select a feature, clearing any previous state. Call [`Self::with_feature_state`] afterwards.
    pub fn with_feature(mut self, feature: &'a Feature) -> Self {
        self.set_feature(feature);
        self
    }

    /// Attach state to the selected feature.
    pub fn with_feature_state(mut self, state: &'a Object) -> Self {
        self.set_feature_state(state);
        self
    }

    fn spatial_input(&self) -> Option<(&[Vec<[f64; 2]>], CanonicalTileId)> {
        let feature = self.feature?;
        Some((feature.geometry()?, feature.geometry_tile().or(self.canonical)?))
    }

    /// Fallback tile for unbound coordinates supplied by [Feature::with_geometry].
    pub fn with_canonical(mut self, tile: CanonicalTileId) -> Self {
        self.canonical = Some(tile);
        self
    }

    /// Set global state overrides for dynamically compiled expressions.
    pub fn with_global_state(mut self, state: crate::GlobalState) -> Self {
        self.globals.global_state = Some(state);
        self
    }

    /// Image names used when no lookup callback is supplied.
    pub fn with_available_images(mut self, images: &'a [String]) -> Self {
        self.available_images = Some(images);
        self
    }

    /// Query an existing sprite dictionary. Takes precedence over the available images.
    /// Each image availability check calls the lookup, including repeated
    /// checks of the same name during a batch. Skipped branches make no calls.
    pub fn with_image_lookup(mut self, lookup: &'a dyn Fn(&str) -> bool) -> Self {
        self.image_lookup = Some(lookup);
        self
    }

    fn has_image(&self, name: &str) -> bool {
        match self.image_lookup {
            Some(lookup) => lookup(name),
            None => self.available_images.is_some_and(|list| list.iter().any(|item| item == name)),
        }
    }

    pub(crate) fn resolve_image(&self, name: String) -> Value {
        let available = !name.is_empty() && self.has_image(&name);
        Value::image(name, available)
    }

    fn geometry_type(&self) -> Option<GeometryType> {
        self.feature.and_then(|f| f.geometry_type)
    }
}

pub type CompoundFn = fn(&EvalCtx, &[Expr], &str) -> EvalResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl CmpOp {
    pub fn name(self) -> &'static str {
        match self {
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Gt => ">",
            CmpOp::Le => "<=",
            CmpOp::Ge => ">=",
        }
    }

    pub(crate) fn accepts(self, order: std::cmp::Ordering) -> bool {
        match self {
            Self::Eq => order.is_eq(),
            Self::Ne => order.is_ne(),
            Self::Lt => order.is_lt(),
            Self::Gt => order.is_gt(),
            Self::Le => order.is_le(),
            Self::Ge => order.is_ge(),
        }
    }

    pub fn is_order(self) -> bool {
        !matches!(self, CmpOp::Eq | CmpOp::Ne)
    }
}

#[derive(Debug, Clone)]
pub struct FormatSection {
    pub content: Expr,
    pub scale: Option<Expr>,
    pub font: Option<Expr>,
    pub text_color: Option<Expr>,
    pub vertical_align: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub ty: Type,
    pub node: Node,
}

#[derive(Debug, Clone)]
pub struct Binding {
    pub expression: Arc<Expr>,
    pub referenced: bool,
}

#[derive(Debug, Clone)]
pub enum Node {
    Literal(Value),
    Compound {
        name: &'static str,
        evaluation: crate::compound::Evaluation,
        evaluator: crate::compound::Evaluator,
        args: Box<[Expr]>,
    },
    Assertion {
        args: Vec<Expr>,
        key: String,
    },
    Coercion {
        args: Vec<Expr>,
        key: String,
    },
    Let {
        bindings: Vec<Binding>,
        result: Box<Expr>,
    },
    Var {
        bound: Arc<Expr>,
        // Used only to describe a failure of the binding limit.
        name: Box<str>,
        key: String,
    },
    At {
        index: Box<Expr>,
        input: Box<Expr>,
        key: String,
    },
    In {
        needle: Box<Expr>,
        haystack: Box<Expr>,
        index: Option<Arc<LiteralIndex>>,
        key: String,
    },
    IndexOf {
        needle: Box<Expr>,
        haystack: Box<Expr>,
        from: Option<Box<Expr>>,
        index: Option<Arc<LiteralIndex>>,
        key: String,
    },
    Slice {
        input: Box<Expr>,
        begin: Box<Expr>,
        end: Option<Box<Expr>>,
        key: String,
    },
    Length {
        input: Box<Expr>,
        key: String,
    },
    Case {
        branches: Vec<(Expr, Expr)>,
        otherwise: Box<Expr>,
    },
    Match {
        input: Box<Expr>,
        cases: Cases,
        outputs: Vec<Expr>,
        otherwise: Box<Expr>,
    },
    Coalesce(Vec<Expr>),
    Step {
        input: Box<Expr>,
        labels: Vec<f64>,
        outputs: Vec<Expr>,
        key: String,
    },
    Interpolate(Arc<InterpolateNode>),
    Comparison {
        op: CmpOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        collator: Option<Box<Expr>>,
        key: String,
    },
    FixedCollator(Arc<Collator>),
    Collator {
        case_sensitive: Box<Expr>,
        diacritic_sensitive: Box<Expr>,
        locale: Option<Box<Expr>>,
    },
    Format(Vec<FormatSection>),
    NumberFormat {
        options_path: Box<str>,
        number: Box<Expr>,
        locale: Option<Box<Expr>>,
        currency: Option<Box<Expr>>,
        unit: Option<Box<Expr>>,
        min: Option<Box<Expr>>,
        max: Option<Box<Expr>>,
    },
    Image(Box<Expr>),
    GlobalState(String),
    Within(Arc<geometry::Within>),
    Distance {
        geometries: Vec<geometry::SimpleGeometry>,
        key: String,
    },
    Semiliteral(Vec<Expr>),
}

fn coalesce(args: &[Expr], ctx: &EvalCtx) -> EvalResult {
    let mut requested = None;
    for (i, arg) in args.iter().enumerate() {
        // Defer allocating an image until a candidate is available. Literal
        // names can stay borrowed even when needed for the final fallback.
        let first = if let Node::Image(expr) = &arg.node {
            let name = expr.eval_text(ctx)?;
            if name.is_empty() {
                continue;
            }
            if ctx.has_image(&name) {
                return Ok(Value::ResolvedImage(Arc::new(ResolvedImage { name: name.into_owned(), available: true })));
            }
            requested.get_or_insert(name)
        } else {
            match arg.evaluate(ctx)? {
                Value::Null => continue,
                Value::ResolvedImage(img) if !img.available => {
                    requested.get_or_insert_with(|| Cow::Owned(Arc::unwrap_or_clone(img).name))
                }
                value => return Ok(value),
            }
        };
        // A trailing null skips this fallback, as does an empty image name.
        if i + 1 == args.len() {
            return Ok(Value::str(first));
        }
    }
    Ok(Value::Null)
}

/// `match` branch labels, all numbers or all strings, sorted and unique, with the
/// position of their output.
impl Expr {
    pub fn literal(ty: Type, v: Value) -> Expr {
        Expr { ty, node: Node::Literal(v) }
    }

    /// Numeric operands are type-checked during parsing. Preserve NaN for a
    /// missing numeric value without applying the conversions of `to-number`.
    pub(crate) fn eval_number(&self, ctx: &EvalCtx) -> Result<f64, RuntimeError> {
        Ok(self.evaluate(ctx)?.as_f64().unwrap_or(f64::NAN))
    }

    /// Property names, delimiters and formatting options are often literal strings.
    pub(crate) fn eval_text(&self, ctx: &EvalCtx) -> Result<Cow<'_, str>, RuntimeError> {
        match &self.node {
            Node::Literal(Value::String(s)) => Ok(Cow::Borrowed(s)),
            Node::Compound { name, args, evaluator: crate::compound::Evaluator::Call(_, key), .. }
                if *name == "concat" =>
            {
                crate::compound::concat(ctx, args, key).map(Cow::Owned)
            }
            _ => Ok(Cow::Owned(self.evaluate(ctx)?.to_js_string())),
        }
    }

    pub(crate) fn each_child(&self, mut visit: impl FnMut(&Expr)) {
        let _ = self.try_each_child(|child| {
            visit(child);
            Some(())
        });
    }

    /// Visit immediate children in source order until the visitor returns None.
    /// Bindings are visited at their let expression, never through a var reference.
    pub(crate) fn try_each_child(&self, mut visit: impl FnMut(&Expr) -> Option<()>) -> Option<()> {
        // Keep the children of Let and Coalesce in sync with find_zoom_curve,
        // which visits them directly to preserve diagnostic priority.
        match &self.node {
            Node::Literal(_) | Node::Var { .. } | Node::GlobalState(_) | Node::Within(_) | Node::Distance { .. } => {}
            Node::Compound { args, .. } => args.iter().try_for_each(visit)?,
            Node::Assertion { args, .. }
            | Node::Coercion { args, .. }
            | Node::Coalesce(args)
            | Node::Semiliteral(args) => args.iter().try_for_each(visit)?,
            Node::Let { bindings, result } => {
                for binding in bindings {
                    visit(&binding.expression)?;
                }
                visit(result)?;
            }
            Node::At { index, input, .. } => {
                visit(index)?;
                visit(input)?;
            }
            Node::In { needle, haystack, .. } => {
                visit(needle)?;
                visit(haystack)?;
            }
            Node::IndexOf { needle, haystack, from, .. } => {
                visit(needle)?;
                visit(haystack)?;
                if let Some(e) = from {
                    visit(e)?;
                }
            }
            Node::Slice { input, begin, end, .. } => {
                visit(input)?;
                visit(begin)?;
                if let Some(e) = end {
                    visit(e)?;
                }
            }
            Node::Length { input, .. } => visit(input)?,
            Node::Case { branches, otherwise } => {
                for (t, o) in branches {
                    visit(t)?;
                    visit(o)?;
                }
                visit(otherwise)?;
            }
            Node::Match { input, outputs, otherwise, .. } => {
                visit(input)?;
                outputs.iter().try_for_each(&mut visit)?;
                visit(otherwise)?;
            }
            Node::Step { input, outputs, .. } => {
                visit(input)?;
                outputs.iter().try_for_each(visit)?;
            }
            Node::Interpolate(n) => {
                visit(&n.input)?;
                n.outputs.iter().try_for_each(visit)?;
            }
            Node::Comparison { lhs, rhs, collator, .. } => {
                visit(lhs)?;
                visit(rhs)?;
                if let Some(c) = collator {
                    visit(c)?;
                }
            }
            Node::FixedCollator(_) => {}
            Node::Collator { case_sensitive, diacritic_sensitive, locale } => {
                visit(case_sensitive)?;
                visit(diacritic_sensitive)?;
                if let Some(l) = locale {
                    visit(l)?;
                }
            }
            Node::Format(sections) => {
                for s in sections {
                    visit(&s.content)?;
                    for e in [&s.scale, &s.font, &s.text_color, &s.vertical_align].into_iter().flatten() {
                        visit(e)?;
                    }
                }
            }
            Node::NumberFormat { number, locale, currency, unit, min, max, .. } => {
                visit(number)?;
                for e in [locale, currency, unit, min, max].into_iter().flatten() {
                    visit(e)?;
                }
            }
            Node::Image(e) => visit(e)?,
        }
        Some(())
    }

    pub fn compound_name(&self) -> Option<&str> {
        if let Node::Compound { name, .. } = &self.node { Some(name) } else { None }
    }

    pub fn evaluate(&self, ctx: &EvalCtx) -> EvalResult {
        match &self.node {
            Node::Literal(v) => Ok(v.clone()),
            Node::Compound { evaluator, args, .. } => evaluator.evaluate(ctx, args),
            Node::Var { bound, name, key } => bindings::resolve(bound, ctx, name, key),
            Node::Let { bindings, result } => {
                let _scope = bindings::Scope::enter(bindings);
                result.evaluate(ctx)
            }
            Node::Assertion { args, key } => {
                for (i, a) in args.iter().enumerate() {
                    let v = a.evaluate(ctx)?;
                    let t = v.type_of();
                    if is_subtype(&self.ty, &t) {
                        return Ok(v);
                    } else if i == args.len() - 1 {
                        return Err(runtime_error(
                            format!("Expected value to be of type {}, but found {t} instead.", self.ty),
                            key,
                        ));
                    }
                }
                Err(runtime_error(format!("The {} assertion requires at least one value.", self.ty), key))
            }
            Node::Coercion { args, key } => self.eval_coercion(ctx, args, key),
            Node::At { index, input, key } => sequence::at(ctx, index, input, key),
            Node::In { needle, haystack, index, key } => {
                sequence::contains(ctx, needle, haystack, index.as_deref(), key)
            }
            Node::IndexOf { needle, haystack, from, index, key } => {
                sequence::index_of(ctx, needle, haystack, from.as_deref(), index.as_deref(), key)
            }
            Node::Slice { input, begin, end, key } => sequence::slice(ctx, input, begin, end.as_deref(), key),
            Node::Length { input, key } => sequence::length(ctx, input, key),
            Node::Case { branches, otherwise } => {
                for (test, out) in branches {
                    if test.evaluate(ctx)?.truthy() {
                        return out.evaluate(ctx);
                    }
                }
                otherwise.evaluate(ctx)
            }
            Node::Match { input, cases, outputs, otherwise } => {
                let v = input.evaluate(ctx)?;
                let found = match &v {
                    Value::Number(n) => cases.number(*n),
                    Value::String(s) => cases.string(s),
                    _ => None,
                };
                let out = found.map_or(&**otherwise, |i| &outputs[i]);
                out.evaluate(ctx)
            }
            Node::Coalesce(args) => coalesce(args, ctx),
            Node::Step { input, labels, outputs, key } => {
                if labels.len() == 1 {
                    return outputs[0].evaluate(ctx);
                }
                let v = input.eval_number(ctx)?;
                if v <= labels[0] {
                    return outputs[0].evaluate(ctx);
                }
                if v >= labels[labels.len() - 1] {
                    return outputs[labels.len() - 1].evaluate(ctx);
                }
                outputs[lower_stop_index(labels, v, key)?].evaluate(ctx)
            }
            Node::Interpolate(node) => node.evaluate(&self.ty, ctx),
            Node::Comparison { op, lhs, rhs, collator, key } => {
                let l = lhs.evaluate(ctx)?;
                let r = rhs.evaluate(ctx)?;
                let untyped = lhs.ty == Type::Value || rhs.ty == Type::Value;
                if op.is_order()
                    && untyped
                    && !matches!((&l, &r), (Value::Number(_), Value::Number(_)) | (Value::String(_), Value::String(_)))
                {
                    return Err(ordering_error(*op, &l, &r, key));
                }
                if let Some(c) = collator {
                    let both_strings = matches!((&l, &r), (Value::String(_), Value::String(_)));
                    if !(!op.is_order() && untyped && !both_strings) {
                        let Value::Collator(c) = c.evaluate(ctx)? else { return Ok(Value::Bool(false)) };
                        let ord = c.compare(l.as_str().unwrap_or(""), r.as_str().unwrap_or(""));
                        return Ok(Value::Bool(op.accepts(ord)));
                    }
                }
                Ok(Value::Bool(compare_values(*op, &l, &r)))
            }
            Node::FixedCollator(c) => Ok(Value::Collator(c.clone())),
            Node::Collator { case_sensitive, diacritic_sensitive, locale } => Ok(Value::Collator(Arc::new(Collator {
                case_sensitive: case_sensitive.evaluate(ctx)?.truthy(),
                diacritic_sensitive: diacritic_sensitive.evaluate(ctx)?.truthy(),
                locale: match locale {
                    Some(l) => Some(l.evaluate(ctx)?.to_js_string()),
                    None => None,
                },
            }))),
            Node::Format(sections) => {
                let mut out = Vec::with_capacity(sections.len());
                for s in sections {
                    let content = s.content.evaluate(ctx)?;
                    let vertical_align = match &s.vertical_align {
                        Some(e) => Some(e.evaluate(ctx)?.to_js_string()),
                        None => None,
                    };
                    if let Value::ResolvedImage(img) = content {
                        out.push(FormattedSection {
                            text: String::new(),
                            image: Some(img),
                            scale: None,
                            font_stack: None,
                            text_color: None,
                            vertical_align,
                        });
                        continue;
                    }
                    let scale = match &s.scale {
                        Some(e) => Some(e.eval_number(ctx)?),
                        None => None,
                    };
                    let font_stack = match &s.font {
                        Some(e) => Some(match e.evaluate(ctx)? {
                            Value::Array(a) => Value::join_text(&a, ","),
                            v => v.to_js_string(),
                        }),
                        None => None,
                    };
                    let text_color = match &s.text_color {
                        Some(e) => match e.evaluate(ctx)? {
                            Value::Color(c) => Some(c),
                            _ => None,
                        },
                        None => None,
                    };
                    out.push(FormattedSection {
                        text: content.to_js_string(),
                        image: None,
                        scale,
                        font_stack,
                        text_color,
                        vertical_align,
                    });
                }
                Ok(Value::Formatted(Arc::new(Formatted { sections: out })))
            }
            Node::NumberFormat { number, locale, currency, unit, min, max, options_path } => {
                let eval_precision = |e: &Option<Box<Expr>>| -> Result<Option<f64>, RuntimeError> {
                    e.as_ref().map(|e| e.eval_number(ctx)).transpose()
                };
                // Evaluate the requested locale for its errors even though formatting uses US separators.
                if let Some(locale) = locale {
                    locale.eval_text(ctx)?;
                }
                let currency = currency.as_deref().map(|e| e.eval_text(ctx)).transpose()?;
                let unit = unit.as_deref().map(|e| e.eval_text(ctx)).transpose()?;
                let options = intl::NumberFormatOptions {
                    currency: currency.as_deref(),
                    unit: unit.as_deref(),
                    min_fraction_digits: eval_precision(min)?,
                    max_fraction_digits: eval_precision(max)?,
                };
                options.validate_precision().map_err(|message| runtime_error(message, options_path))?;
                Ok(Value::str(&intl::format_number(number.eval_number(ctx)?, &options)))
            }
            Node::Image(e) => Ok(ctx.resolve_image(e.eval_text(ctx)?.into_owned())),
            Node::GlobalState(key) => Ok(ctx.globals.lookup_state(key, ctx.globals.state_defaults.as_deref()).clone()),
            Node::Within(polygons) => Ok(Value::Bool(match ctx.spatial_input() {
                Some((g, c)) => polygons.contains(ctx.geometry_type(), g, c),
                _ => false,
            })),
            Node::Distance { geometries, key } => Ok(Value::Number(match ctx.spatial_input() {
                Some((g, c)) => geometry::distance(ctx.geometry_type(), g, c, geometries)
                    .ok_or_else(|| runtime_error("A geometry is missing a point required by 'distance'.", key))?,
                _ => f64::NAN,
            })),
            Node::Semiliteral(items) => {
                Ok(Value::Array(items.iter().map(|e| e.evaluate(ctx)).collect::<Result<_, _>>()?))
            }
        }
    }
}

#[cold]
fn ordering_error(op: CmpOp, lhs: &Value, rhs: &Value, key: &str) -> RuntimeError {
    runtime_error(
        format!(
            "Expected arguments for \"{}\" to be (string, string) or (number, number), but found ({}, {}) instead.",
            op.name(),
            lhs.type_of().kind(),
            rhs.type_of().kind()
        ),
        key,
    )
}

pub(crate) fn compare_values(op: CmpOp, left: &Value, right: &Value) -> bool {
    match op {
        CmpOp::Eq => left.strict_eq(right),
        CmpOp::Ne => !left.strict_eq(right),
        _ => match (left, right) {
            (Value::Number(a), Value::Number(b)) => a.partial_cmp(b).is_some_and(|order| op.accepts(order)),
            (Value::String(a), Value::String(b)) => {
                // ECMAScript orders strings by UTF-16 code units, including surrogate pairs.
                let order =
                    if a.is_ascii() && b.is_ascii() { a.cmp(b) } else { a.encode_utf16().cmp(b.encode_utf16()) };
                op.accepts(order)
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod traversal_tests {
    use super::*;

    #[test]
    fn stopping_in_a_match_arm_skips_later_arms_and_fallback() {
        let input = serde_json::json!(["match", ["get", "k"], "a", 1, "b", 2, 3]);
        let expr = crate::compile_expression(&input, &serde_json::Value::Null, None).unwrap();
        let mut visited = 0;
        let result = expr.expr.try_each_child(|child| {
            visited += 1;
            (!matches!(child.node, Node::Literal(_))).then_some(())
        });
        assert_eq!(result, None);
        assert_eq!(visited, 2);
        let mut all = 0;
        expr.expr.each_child(|_| all += 1);
        assert_eq!(all, 4);
    }
}
