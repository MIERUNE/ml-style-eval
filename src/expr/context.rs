//! Camera inputs and per-feature evaluation state.
use super::{CanonicalTileId, Feature, GeometryType};
use crate::{Object, Value};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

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

    pub(super) fn spatial_input(&self) -> Option<(&[Vec<[f64; 2]>], CanonicalTileId)> {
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

    pub(super) fn has_image(&self, name: &str) -> bool {
        match self.image_lookup {
            Some(lookup) => lookup(name),
            None => self.available_images.is_some_and(|list| list.iter().any(|item| item == name)),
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
