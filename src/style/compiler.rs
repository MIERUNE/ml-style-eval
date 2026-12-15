use super::{
    CompiledLayers, Layer, LayerRefs, LayerType, Layout, Paint, inherited,
    programs::{Declaration, ExpressionState, Programs, compile_properties},
};
use crate::{GlobalState, ParseError, PropValue, Value, filter::compile_filter_with_state, hash::HashMap};
use serde_json::Value as J;
use std::sync::Arc;

impl Layer {
    /// Create a layer for the given source with all properties supplied by the built-in defaults.
    pub(super) fn with_defaults(id: &str, ty: LayerType, source: &str) -> Layer {
        let state = Arc::default();
        let mut layer = compile_layer_as(
            None,
            ExpressionState::Shared(&state),
            LayerInput::new(&J::Null, None),
            ty,
            &mut Programs::default(),
            &mut |_, _| {},
        );
        layer.id = id.to_string();
        layer.source = Some(source.to_string());
        layer
    }
}

/// A problem that made the compiler skip a layer, or compile part of it to a fallback: the
/// default of a property, or no filter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayerDiagnostic {
    /// Index in the original `layers` array.
    pub layer_index: usize,
    /// ID of the layer, if present.
    pub layer_id: Option<String>,
    /// Location within the layer, including the expression argument when available.
    pub path: String,
    /// The property or expression compiler's message.
    pub message: String,
}

/// Compile style layers using the document's initial state and inherited declarations.
///
/// The compiler borrows the style. Compiled layers own their data and can outlive it.
///
/// The built-in reference supplies property types and defaults for supported layers.
///
/// ```
/// use ml_style_eval::{Value, style::{Paint, StyleCompiler}};
/// use serde_json::json;
///
/// let style = json!({
///     "version": 8,
///     "layers": [{"id": "water", "type": "fill", "paint": {"fill-opacity": 0.6}}]
/// });
/// let compiled = StyleCompiler::new(&style);
/// let water = &compiled.compile()[0];
/// let opacity = water.paint(Paint::FillOpacity).evaluate(&ml_style_eval::EvalCtx::at_zoom(8.));
/// assert!(matches!(opacity, Value::Number(value) if value == 0.6));
/// ```
pub struct StyleCompiler<'a> {
    spec: Option<&'a J>,
    layers: &'a [J],
    pub(super) parents: LayerRefs<'a>,
    state: GlobalState,
    separate_state: Option<J>,
    dynamic: bool,
}

impl<'a> StyleCompiler<'a> {
    /// Borrow layer definitions and use the built-in property reference.
    pub fn new(style: &'a J) -> Self {
        Self::build(style, None)
    }

    /// Read property declarations from the supplied MapLibre v8 layout and paint sections.
    /// Expressions still use this crate's operator and value implementations.
    #[cfg(test)]
    pub(crate) fn with_spec(style: &'a J, spec: &'a J) -> Self {
        Self::build(style, Some(spec))
    }

    fn build(style: &'a J, spec: Option<&'a J>) -> Self {
        let layers = style["layers"].as_array().map(Vec::as_slice).unwrap_or_default();
        let parents = LayerRefs::new(layers);
        let state = crate::GlobalState::defaults(&style["state"]);
        // Array and object equality uses identity. Preserve independent objects across
        // expressions, while sharing the common case of scalar-only state (including empty).
        let separate_state = state
            .values()
            .any(|v| matches!(v, Value::Array(_) | Value::Object(_)))
            .then(|| J::Object(state.iter().map(|(key, value)| (key.to_string(), value.to_json())).collect()));
        Self { spec, layers, parents, state: GlobalState(Arc::new(state)), separate_state, dynamic: false }
    }

    /// Leave global state reads dynamic in layer properties and filters.
    /// Each key supplied by the evaluation context overrides the declared default,
    /// including explicit nulls. By default the compiler binds the declared values.
    #[must_use]
    pub fn with_dynamic_global_state(mut self) -> Self {
        self.dynamic = true;
        self
    }

    /// The initial values declared by the style.
    pub fn global_state(&self) -> &GlobalState {
        &self.state
    }

    fn expression_state(&self) -> ExpressionState<'_> {
        if self.dynamic {
            return ExpressionState::Dynamic(&self.state.0);
        }
        match &self.separate_state {
            Some(state) => ExpressionState::Separate(state),
            None => ExpressionState::Shared(&self.state.0),
        }
    }

    /// Return compiled layers in their original order, omitting entries without a layer type.
    /// [`Layer::same_layout`] and [`Layer::same_ref`] refer to this original order.
    /// Consume the collection in order to preserve these indices.
    pub fn compile(&self) -> CompiledLayers {
        CompiledLayers(self.compile_reporting(&mut |_, _, _| {}))
    }

    /// Keep the original programs and prepare additional paint expressions for
    /// features passing each layer's filter. Recompile after editing the style.
    /// Custom property references use the original programs throughout.
    /// Sharing indices refer to the original order, as in [`Self::compile`].
    pub fn compile_filtered(&self) -> CompiledLayers<super::FilteredLayer> {
        let mut plans = super::filtered::Specializations::default();
        let layers = self.compile_layers(None, &mut |_, _, _| {}, |i, layer, paint| {
            if self.spec.is_none() {
                plans.collect(i, layer, paint);
            }
        });
        CompiledLayers(plans.compile(layers))
    }

    /// The layers, as [`compile`](Self::compile) returns them, and the problems compiling them:
    /// layers skipped for lack of a `type`, filter and property expressions that do not
    /// compile, values that do not convert to the property type, and properties missing from
    /// the layer type's property table. Properties of layer types missing from the table are
    /// not compiled, so not reported either.
    ///
    /// Locations refer to the layer receiving the value, including values inherited through
    /// `ref`. This reports what compilation meets and does not validate the full style
    /// document.
    pub fn compile_with_diagnostics(&self) -> (CompiledLayers, Vec<LayerDiagnostic>) {
        self.compile_cached(None)
    }

    pub(super) fn compile_cached(
        &self,
        reuse: Option<super::incremental::Reuse<'a>>,
    ) -> (CompiledLayers, Vec<LayerDiagnostic>) {
        let mut diagnostics = Vec::new();
        let layers = self.compile_layers(
            reuse,
            &mut |layer_index, path, message| {
                let layer_id = self.layers[layer_index]["id"].as_str().map(str::to_owned);
                diagnostics.push(LayerDiagnostic { layer_index, layer_id, path, message });
            },
            |_, _, _| {},
        );
        (CompiledLayers(layers), diagnostics)
    }

    /// The problems [`compile_with_diagnostics`](Self::compile_with_diagnostics) reports.
    pub fn layer_diagnostics(&self) -> Vec<LayerDiagnostic> {
        self.compile_with_diagnostics().1
    }

    fn compile_reporting(&self, report: &mut dyn FnMut(usize, String, String)) -> Vec<Layer> {
        self.compile_layers(None, report, |_, _, _| {})
    }

    fn compile_layers(
        &self,
        reuse: Option<super::incremental::Reuse<'a>>,
        report: &mut dyn FnMut(usize, String, String),
        mut finish: impl FnMut(usize, &Layer, &J),
    ) -> Vec<Layer> {
        let mut layers = Vec::with_capacity(self.layers.len());
        let mut layouts = HashMap::default();
        let mut refs = HashMap::default();
        let mut programs = Programs::default();
        programs.reuse = reuse;
        for (index, definition) in self.layers.iter().enumerate() {
            let input = LayerInput::new(definition, self.parents.parent(definition));
            let Some(name) = input.ty.as_str() else {
                report(index, "type".into(), "Expected a string layer type. The layer is skipped.".into());
                continue;
            };
            let ty = LayerType::parse(name);
            let mut report = |path, message| report(index, path, message);
            let state = self.expression_state();
            let mut layer = compile_layer_as(self.spec, state, input, ty, &mut programs, &mut report);
            // Preserve missing vs explicit null and compare the original JSON, including
            // nested expressions. A ref group refines a layout group by its zoom bounds.
            layer.same_layout = *layouts.entry(input.layout_key()).or_insert(layers.len());
            let key = (layer.same_layout, input.minzoom, input.maxzoom);
            layer.same_ref = *refs.entry(key).or_insert(layers.len());
            finish(layers.len(), &layer, input.paint);
            layers.push(layer);
        }
        layers
    }
}

/// Receives the location within the layer and the message of each problem compiling it.
pub(super) type Report<'r> = &'r mut dyn FnMut(String, String);

// Borrow the same raw fields for compilation and grouping. An omitted property
// and an explicit null must remain distinct in both grouping keys.
#[derive(Clone, Copy)]
struct LayerInput<'a> {
    ty: &'a J,
    source: Option<&'a J>,
    source_layer: Option<&'a J>,
    filter: Option<&'a J>,
    layout: Option<&'a J>,
    minzoom: Option<&'a J>,
    maxzoom: Option<&'a J>,
    id: &'a J,
    paint: &'a J,
}

impl<'a> LayerInput<'a> {
    fn new(layer: &'a J, parent: Option<&'a J>) -> Self {
        let get = |key| inherited(layer, parent, key);
        Self {
            ty: get("type").unwrap_or(&J::Null),
            source: get("source"),
            source_layer: get("source-layer"),
            filter: get("filter"),
            layout: get("layout"),
            minzoom: get("minzoom"),
            maxzoom: get("maxzoom"),
            id: &layer["id"],
            paint: &layer["paint"],
        }
    }

    fn layout_key(&self) -> LayoutKey<'a> {
        LayoutKey([Some(self.ty), self.source, self.source_layer, self.filter, self.layout])
    }
}

// Hash the JSON values without the sorting that serde_json does for objects.
#[derive(PartialEq, Eq)]
struct LayoutKey<'a>([Option<&'a J>; 5]);

impl std::hash::Hash for LayoutKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for value in self.0 {
            match value {
                Some(value) => crate::hash::hash_json(value, state),
                None => state.write_u8(7),
            }
        }
    }
}

pub(super) fn accepts_filter(ty: &LayerType, filter: &crate::Expression) -> bool {
    *ty == LayerType::Symbol
        || !filter.dependencies().intersects(crate::Dependencies::PITCH | crate::Dependencies::BEARING)
}

/// Resolve a layer's defaults and declarations using the chosen property reference.
fn compile_layer_as<'a>(
    spec: Option<&'a J>,
    state: ExpressionState<'_>,
    layer: LayerInput<'a>,
    ty: LayerType,
    programs: &mut Programs<'a>,
    report: Report<'_>,
) -> Layer {
    let mut has_uncompiled_inputs = match spec {
        None => ty.index().is_none(),
        Some(spec) => [("layout", layer.layout), ("paint", Some(layer.paint))].iter().any(|(kind, given)| {
            given.is_some_and(|v| v.as_object().is_some_and(|o| !o.is_empty()))
                && !spec[format!("{kind}_{}", ty.name())].is_object()
        }),
    };
    let report = &mut |path, message| {
        has_uncompiled_inputs = true;
        report(path, message);
    };
    let filter = layer.filter.filter(|f| !f.is_null()).and_then(|f| {
        programs
            .get(Declaration::Filter, f, || state.compile(|bound| compile_filter_with_state(f, bound)))
            .and_then(|e| {
                if !accepts_filter(&ty, &e) {
                    return Err(vec![ParseError { path: String::new(), message: crate::ANGLE_ERROR.into() }]);
                }
                Ok(e)
            })
            .map_err(|errors| {
                for error in errors {
                    report(format!("filter{}", error.path), error.message);
                }
            })
            .ok()
    });
    let layout = compile_properties::<Layout>(spec, state, layer.layout.unwrap_or(&J::Null), &ty, programs, report);
    let paint = compile_properties::<Paint>(spec, state, layer.paint, &ty, programs, report);
    let needs_geometry = filter.as_ref().is_some_and(|f| f.needs_geometry())
        || layout.values().chain(paint.values()).any(PropValue::needs_geometry);
    Layer {
        id: layer.id.as_str().unwrap_or("").to_string(),
        ty,
        source: layer.source.and_then(J::as_str).map(String::from),
        source_layer: layer.source_layer.and_then(J::as_str).map(String::from),
        minzoom: layer.minzoom.and_then(J::as_f64).unwrap_or(f64::NEG_INFINITY),
        maxzoom: layer.maxzoom.and_then(J::as_f64).unwrap_or(f64::INFINITY),
        filter,
        layout,
        paint,
        needs_geometry,
        has_uncompiled_inputs,
        same_layout: 0,
        same_ref: 0,
    }
}

#[cfg(test)]
#[path = "custom_reference_tests.rs"]
mod custom_reference_tests;
