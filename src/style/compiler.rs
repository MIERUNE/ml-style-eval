use super::validation::{Diagnostic, DiagnosticCode, Severity};
use super::{
    CompiledLayers, Layer, LayerRefs, LayerType, Layout, Paint,
    compatibility::LayerInput,
    programs::{Declaration, ExpressionState, Prehashed, Programs, Syntax, compile_properties},
};
use crate::{GlobalState, ParseError, PropValue, Value, filter::compile_filter_with_state, hash::HashMap};
use alloc::string::String;
use alloc::string::ToString;
use alloc::sync::Arc;
use alloc::vec::Vec;
use serde_json::Value as J;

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

/// Compile style layers using the document's initial state and inherited declarations.
///
/// For full-document validation and compilation, use [`Document::parse`](super::Document::parse).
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
    /// [`Layer::layout_group_index`] and [`Layer::layout_zoom_group_index`] index the returned collection after omissions.
    /// Consume the collection in order to preserve these indices.
    pub fn compile(&self) -> CompiledLayers {
        CompiledLayers(self.compile_reporting(&mut |_, _, _| {}))
    }

    /// Keep the original programs and prepare additional paint expressions for
    /// features passing each layer's filter. Recompile after editing the style.
    /// Custom property references use the original programs throughout.
    /// Sharing indices refer to the returned collection, as in [`Self::compile`].
    pub fn compile_filtered(&self) -> CompiledLayers<super::FilteredLayer> {
        let mut plans = super::filtered::Specializations::default();
        let layers = self.compile_layers(None, &mut |_, _, _| {}, |_, i, layer, paint| {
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
    /// Each error has code [`DiagnosticCode::Compilation`] and a document-relative path
    /// such as `layers[2].filter`, matching [`validate`](super::validate).
    /// Locations refer to the layer receiving the value, including values inherited through
    /// `ref`. This reports what compilation meets and does not validate the full style
    /// document.
    pub fn compile_with_diagnostics(&self) -> (CompiledLayers, Vec<Diagnostic>) {
        self.compile_cached(None, |_| {})
    }

    pub(super) fn compile_cached(
        &self,
        reuse: Option<super::incremental::Reuse<'a>>,
        mut record_source: impl FnMut(usize),
    ) -> (CompiledLayers, Vec<Diagnostic>) {
        let mut diagnostics = Vec::new();
        let layers = self.compile_layers(
            reuse,
            &mut |layer_index, path, message| {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: DiagnosticCode::Compilation,
                    path: format!("layers[{layer_index}].{path}"),
                    message,
                });
            },
            |source, _, _, _| record_source(source),
        );
        (CompiledLayers(layers), diagnostics)
    }

    /// The problems [`compile_with_diagnostics`](Self::compile_with_diagnostics) reports.
    pub fn layer_diagnostics(&self) -> Vec<Diagnostic> {
        self.compile_with_diagnostics().1
    }

    fn compile_reporting(&self, report: &mut dyn FnMut(usize, String, String)) -> Vec<Layer> {
        self.compile_layers(None, report, |_, _, _, _| {})
    }

    fn compile_layers(
        &self,
        reuse: Option<super::incremental::Reuse<'a>>,
        report: &mut dyn FnMut(usize, String, String),
        mut finish: impl FnMut(usize, usize, &Layer, &J),
    ) -> Vec<Layer> {
        let mut layers = Vec::with_capacity(self.layers.len());
        let mut layouts = HashMap::default();
        let mut refs = HashMap::default();
        let mut programs = Programs::default();
        programs.reuse = reuse;
        for (index, definition) in self.layers.iter().enumerate() {
            let input = LayerInput::new(definition, self.parents.parent(definition));
            let Some(name) = input.ty.and_then(J::as_str) else {
                report(index, "type".into(), "Expected a string layer type. The layer is skipped.".into());
                continue;
            };
            let ty = LayerType::parse(name);
            let mut report = |path, message| report(index, path, message);
            let state = self.expression_state();
            let mut layer = compile_layer_as(self.spec, state, input, ty, &mut programs, &mut report);
            // Preserve missing vs explicit null and compare the original JSON, including
            // nested expressions. A ref group refines a layout group by its zoom bounds.
            let layout = input.layout_key();
            let zoom = input.zoom_key();
            // Never hash or compare an over-depth declaration, even after it
            // fell back to a default. A layout wraps each expression in a map.
            let bounded = |value: &J| match value.as_object() {
                Some(fields) => fields.values().all(|v| crate::check_expression_depth(v).is_ok()),
                None => crate::check_expression_depth(value).is_ok(),
            };
            if layout.iter().chain(&zoom).flatten().copied().all(bounded) {
                let layout_key = Prehashed::new(LayoutKey(layout));
                layer.layout_group_index = *layouts.entry(layout_key).or_insert(layers.len());
                let key = (layer.layout_group_index, zoom);
                layer.layout_zoom_group_index = *refs.entry(key).or_insert(layers.len());
            } else {
                layer.layout_group_index = layers.len();
                layer.layout_zoom_group_index = layers.len();
            }
            finish(index, layers.len(), &layer, input.paint);
            layers.push(layer);
        }
        layers
    }
}

/// Receives the location within the layer and the message of each problem compiling it.
pub(super) type Report<'r> = &'r mut dyn FnMut(String, String);

#[derive(Eq)]
struct LayoutKey<'a, const N: usize>([Option<&'a J>; N]);

impl<const N: usize> PartialEq for LayoutKey<'_, N> {
    fn eq(&self, other: &Self) -> bool {
        // The layout declaration order is immaterial. Inside each property and
        // the filter, expressions can observe object order and the sign of zero.
        self.0.iter().zip(&other.0).all(|(&a, &b)| match (a, b) {
            (Some(J::Object(a)), Some(J::Object(b))) => {
                a.len() == b.len() && a.iter().all(|(key, value)| b.get(key).map(Syntax) == Some(Syntax(value)))
            }
            _ => a.map(Syntax) == b.map(Syntax),
        })
    }
}

impl<const N: usize> core::hash::Hash for LayoutKey<'_, N> {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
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
        min_zoom: layer.minzoom.and_then(J::as_f64).unwrap_or(f64::NEG_INFINITY),
        max_zoom: layer.maxzoom.and_then(J::as_f64).unwrap_or(f64::INFINITY),
        filter,
        layout,
        paint,
        needs_geometry,
        has_uncompiled_inputs,
        layout_group_index: 0,
        layout_zoom_group_index: 0,
    }
}

#[cfg(test)]
#[path = "custom_reference_tests.rs"]
mod custom_reference_tests;
