//! Camera inputs and per-feature evaluation state.
use super::{CanonicalTileId, Feature, GeometryType};
use crate::{Object, Value};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

/// Camera inputs and dynamic global state. Start from [`Globals::at_zoom`] and chain the `with_` methods.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[must_use]
pub struct Globals {
    /// Defaults to zoom 0. Pass `f64::NAN` to represent an unspecified zoom.
    pub zoom: f64,
    /// Camera pitch in degrees for symbol filters. Defaults to zero.
    pub pitch: f64,
    /// Camera bearing in degrees for symbol filters. Defaults to zero.
    pub bearing: f64,
    /// Symbol depth relative to the map center. Defaults to one.
    pub distance_from_camera: f64,
    /// Overrides for expressions compiled with dynamic global state.
    pub global_state: Option<crate::GlobalState>,
    pub(crate) state_defaults: Option<Arc<Object>>,
}

impl Default for Globals {
    fn default() -> Self {
        Self { zoom: 0., pitch: 0., bearing: 0., distance_from_camera: 1., global_state: None, state_defaults: None }
    }
}

impl Globals {
    /// Set the symbol depth along the camera view, divided by the depth at the map center.
    /// An unpitched map has a ratio of one everywhere.
    pub fn with_distance_from_camera(mut self, distance: f64) -> Self {
        self.distance_from_camera = distance;
        self
    }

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
}

/// Camera, global state and sprite resources shared across features and tiles.
/// Cloning this snapshot shares the state and borrows the same image resources.
#[derive(Clone, Default)]
#[non_exhaustive]
#[must_use]
pub struct Environment<'a> {
    /// Camera and global state inputs.
    pub globals: Globals,
    /// Optional tile zoom for layer filters. Paint still uses the display zoom.
    pub filter_zoom: Option<f64>,
    /// Image names used when no lookup callback is supplied.
    pub available_images: Option<&'a [String]>,
    /// Query an existing sprite dictionary. Takes precedence over `available_images`.
    pub image_lookup: Option<&'a dyn Fn(&str) -> bool>,
    /// Answer `is-supported-script` for a text. Without it every text is supported.
    pub script_support: Option<&'a dyn Fn(&str) -> bool>,
}

impl<'a> Environment<'a> {
    /// Start with the given camera and state inputs.
    pub fn new(globals: Globals) -> Self {
        Self { globals, ..Self::default() }
    }

    /// Start at the given display zoom.
    pub fn at_zoom(zoom: f64) -> Self {
        Self::new(Globals::at_zoom(zoom))
    }

    /// Set the zoom used by filter and layer scans. Defaults to the display zoom.
    /// Pass the integer tile zoom used for filtering, including any overscaling.
    /// Direct expression and filter evaluations use the context zoom.
    pub fn with_filter_zoom(mut self, zoom: f64) -> Self {
        self.filter_zoom = Some(zoom);
        self
    }

    /// Supply overrides for dynamically compiled expressions.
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

    /// Decide `is-supported-script` in the host, for example from its text shaping
    /// and right-to-left support. Without a callback the expression is true for every text.
    ///
    /// The answer must depend only on the text while this environment is in use.
    /// Scans can evaluate a shared expression once for several layers.
    ///
    /// ```
    /// use ml_style_vm::{Environment, EvalContext, Feature, Properties, Value, compile_filter};
    /// use serde_json::json;
    ///
    /// let filter = compile_filter(&json!(["is-supported-script", ["get", "name"]]), None).unwrap();
    /// let name = [("name".into(), Value::from("مرحبا"))].into_iter().collect();
    /// let feature = Feature::new(Properties::Object(std::sync::Arc::new(name)));
    /// assert!(filter.evaluate(&EvalContext::new(&feature)).is_truthy());
    ///
    /// let latin_only = |text: &str| text.is_ascii();
    /// let env = Environment::default().with_script_support(&latin_only);
    /// let ctx = EvalContext::from(&env).with_feature(&feature);
    /// assert!(!filter.evaluate(&ctx).is_truthy());
    /// ```
    pub fn with_script_support(mut self, supports: &'a dyn Fn(&str) -> bool) -> Self {
        self.script_support = Some(supports);
        self
    }
}

impl<'a> From<&Environment<'a>> for EvalContext<'a> {
    fn from(env: &Environment<'a>) -> Self {
        Self { environment: env.clone(), ..Self::default() }
    }
}

/// Inputs for one evaluation. Build it once with [`EvalContext::at_zoom`] and the `with_`
/// methods, then reuse it across features with [`EvalContext::set_feature`].
#[derive(Clone, Default)]
#[non_exhaustive]
#[must_use]
pub struct EvalContext<'a> {
    pub(crate) environment: Environment<'a>,
    /// Input to `heatmap-density`.
    pub heatmap_density: Option<f64>,
    /// Input to `elevation`.
    pub elevation: Option<f64>,
    /// Fraction along the line for `line-progress`.
    pub line_progress: Option<f64>,
    /// Running result read by `accumulated`.
    pub accumulated: Option<Value>,

    pub(crate) feature: Option<&'a Feature>,
    pub(crate) feature_state: Option<&'a Object>,
    /// Tile used to locate feature geometry for spatial expressions.
    pub canonical: Option<CanonicalTileId>,
}

impl<'a> EvalContext<'a> {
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
        Self { environment: Environment::new(globals), ..Self::default() }
    }

    /// Shared inputs for this evaluation.
    pub fn environment(&self) -> &Environment<'a> {
        &self.environment
    }

    /// Camera and state inputs for this evaluation.
    pub fn globals(&self) -> &Globals {
        &self.environment.globals
    }

    /// Change the display zoom while preserving the other inputs.
    pub fn set_zoom(&mut self, zoom: f64) {
        self.environment.globals.zoom = zoom;
    }

    /// Replace camera and state inputs for individual evaluations.
    pub fn set_globals(&mut self, globals: Globals) {
        self.environment.globals = globals;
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

    pub(super) fn spatial_input(&self) -> Option<(&[Vec<[f64; 2]>], CanonicalTileId)> {
        let feature = self.feature?;
        Some((feature.geometry()?, feature.geometry_tile().or(self.canonical)?))
    }

    /// Fallback tile for unbound coordinates supplied by [Feature::with_geometry].
    pub fn with_canonical(mut self, tile: CanonicalTileId) -> Self {
        self.canonical = Some(tile);
        self
    }

    /// Set runtime overrides for the style's global state defaults.
    pub fn with_global_state(mut self, state: crate::GlobalState) -> Self {
        self.environment.globals.global_state = Some(state);
        self
    }

    /// Image names used when no lookup callback is supplied.
    pub fn with_available_images(mut self, images: &'a [String]) -> Self {
        self.environment.available_images = Some(images);
        self
    }

    /// Query an existing sprite dictionary. Takes precedence over the available images.
    /// Each image availability check calls the lookup, including repeated
    /// checks of the same name during a batch. Skipped branches make no calls.
    pub fn with_image_lookup(mut self, lookup: &'a dyn Fn(&str) -> bool) -> Self {
        self.environment.image_lookup = Some(lookup);
        self
    }

    /// Decide `is-supported-script` in the host. See [`Environment::with_script_support`].
    pub fn with_script_support(mut self, supports: &'a dyn Fn(&str) -> bool) -> Self {
        self.environment.script_support = Some(supports);
        self
    }

    pub(super) fn has_image(&self, name: &str) -> bool {
        match self.environment.image_lookup {
            Some(lookup) => lookup(name),
            None => self.environment.available_images.is_some_and(|list| list.iter().any(|item| item == name)),
        }
    }

    pub(crate) fn resolve_image(&self, name: String) -> Value {
        let available = !name.is_empty() && self.has_image(&name);
        Value::image(name, available)
    }

    pub(super) fn geometry_type(&self) -> Option<GeometryType> {
        self.feature.and_then(|f| f.geometry_type)
    }
}

#[cfg(test)]
mod script_support_tests {
    use crate::{Environment, EvalContext, Feature, Properties, Value, compile_expression, compile_filter};
    use alloc::{string::String, sync::Arc, vec::Vec};
    use core::cell::RefCell;
    use serde_json::json;

    fn named(name: &str) -> Feature {
        Feature::new(Properties::Object(Arc::new([("name".into(), Value::from(name))].into_iter().collect())))
    }

    #[test]
    fn script_support_defaults_to_true_without_reading_the_text() {
        let spec = json!({"type": "boolean"});
        // The text fails to evaluate, which only matters once a host asks for it.
        let broken = json!(["is-supported-script", ["string", ["get", "name"]]]);
        let e = compile_expression(&broken, &spec, None).unwrap();
        assert!(e.try_evaluate(&EvalContext::default()).unwrap().is_truthy());
        let never = |_: &str| false;
        assert!(e.try_evaluate(&EvalContext::default().with_script_support(&never)).is_err());
    }

    #[test]
    fn script_support_asks_the_host_with_the_evaluated_text() {
        let asked = RefCell::new(Vec::<String>::new());
        let ascii = |text: &str| {
            asked.borrow_mut().push(text.into());
            text.is_ascii()
        };
        let env = Environment::default().with_script_support(&ascii);
        let filter = compile_filter(&json!(["is-supported-script", ["get", "name"]]), None).unwrap();
        for (name, expected) in [("Tokyo", true), ("東京", false)] {
            let feature = named(name);
            let ctx = EvalContext::from(&env).with_feature(&feature);
            assert_eq!(filter.evaluate(&ctx).is_truthy(), expected);
            let plan = crate::plan::FilterPlan::new(&[Arc::new(filter.clone())]);
            let mut out = [!expected];
            plan.evaluate(&ctx, &mut out);
            assert_eq!(out, [expected]);
        }
        assert_eq!(*asked.borrow(), ["Tokyo", "Tokyo", "東京", "東京"]);
    }

    #[test]
    fn script_support_is_not_folded_for_literal_text() {
        let e = compile_expression(&json!(["is-supported-script", "abc"]), &json!({"type": "boolean"}), None).unwrap();
        assert!(e.dependencies().contains(crate::analysis::Dependencies::SUPPORTED_SCRIPT));
        let never = |_: &str| false;
        assert!(e.evaluate(&EvalContext::default()).is_truthy());
        assert!(!e.evaluate(&EvalContext::default().with_script_support(&never)).is_truthy());
    }
}
