//! Read layer, source and resource declarations from MapLibre style JSON.
//! The resulting layers contain the filter and property programs used for evaluation.

#[cfg(feature = "archive")]
use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;
mod analysis;
pub(crate) mod batch;
mod compatibility;
mod compiler;
mod filtered;
mod incremental;
mod migrate;
mod optimize;
mod prepared;
mod programs;
pub(crate) use programs::Syntax;
pub(crate) mod properties;
pub(crate) mod root;
#[cfg(test)]
mod tests;
mod tokens;
mod validation;

pub use crate::keys::{LayerType, Layout, Light, Paint, Projection, Sky, Terrain, values};
pub use analysis::{SourceRequirements, StyleRequirements};
pub use batch::Property;
pub use compiler::StyleCompiler;
pub use filtered::{FilteredLayer, MatchedPaint};
pub use incremental::IncrementalCompiler;
pub use migrate::{MigrationReport, migrate};
pub use optimize::{OptimizationOptions, OptimizationReport, optimize, optimize_with_options};
pub use prepared::{PreparedDocument, PreparedProperty, PreparedPropertyScan};
pub use properties::{Declared, Key, PropertyMap, PropertyName};
pub use root::{RootKey, RootProperties};
pub use tokens::resolve_tokens;
pub(crate) use tokens::token_ranges;
pub use validation::{Diagnostic, DiagnosticCode, Severity, lint, validate};

use crate::{Expression, Object, PropValue, Value, hash::HashMap, source::Source};
use alloc::sync::Arc;
use serde_json::Value as J;

// Look up the original definition once per ref. Do not follow ref chains.
// Duplicate IDs use the last definition, including forward references.
#[derive(Default)]
struct LayerRefs<'a>(alloc::collections::BTreeMap<&'a str, &'a J>);

impl<'a> LayerRefs<'a> {
    fn new(layers: &'a [J]) -> Self {
        if !layers.iter().any(|layer| layer["ref"].is_string()) {
            return Self::default();
        }
        Self(layers.iter().filter_map(|l| Some((l["id"].as_str()?, l))).collect())
    }

    fn parent(&self, layer: &J) -> Option<&'a J> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(layer["ref"].as_str()?).copied()
    }
}

// Only a missing parent field falls back to the child. Explicit null overrides it.
fn inherited<'a>(layer: &'a J, parent: Option<&'a J>, key: &str) -> Option<&'a J> {
    parent.filter(|_| compatibility::inherits(key)).and_then(|p| p.get(key)).or_else(|| layer.get(key))
}

/// Layers in compilation order. Sharing indices refer to this order.
/// Consume the collection to transfer layers in order to a renderer.
///
/// ```compile_fail
/// fn reorder(mut layers: ml_style_eval::style::CompiledLayers) {
///     layers.reverse();
/// }
/// ```
#[derive(Debug)]
pub struct CompiledLayers<T = Layer>(Vec<T>);

impl<T> core::ops::Deref for CompiledLayers<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'a, T> IntoIterator for &'a CompiledLayers<T> {
    type Item = &'a T;
    type IntoIter = core::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T> IntoIterator for CompiledLayers<T> {
    type Item = T;
    type IntoIter = alloc::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl CompiledLayers {
    /// A standalone layer with default properties and both sharing indices set to zero.
    pub fn with_defaults(id: &str, ty: LayerType, source: &str) -> Self {
        Self(vec![Layer::with_defaults(id, ty, source)])
    }
}

/// A read-only compiled style. Edit the source JSON and use
/// [`IncrementalCompiler::update`] to recompute dependency and sharing metadata.
///
/// ```compile_fail
/// fn reorder(doc: &mut ml_style_eval::style::Document) {
///     doc.layers.remove(0);
/// }
/// ```
///
/// ```compile_fail
/// fn replace_state(doc: &mut ml_style_eval::style::Document) {
///     doc.global_state = Default::default();
/// }
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct Document {
    /// Global lighting, including defaults when the section is present.
    pub(crate) light: Option<RootProperties<Light>>,
    /// Sky colors and atmospheric blending.
    pub(crate) sky: Option<RootProperties<Sky>>,
    /// Raster DEM source name and exaggeration.
    pub(crate) terrain: Option<RootProperties<Terrain>>,
    /// Projection name or transition state.
    pub(crate) projection: Option<RootProperties<Projection>>,
    /// Source declarations in their original order.
    pub(crate) sources: Vec<(String, Source)>,
    /// Sprite atlases declared by this style.
    pub(crate) sprites: Vec<Sprite>,
    /// Template used to request font glyph ranges.
    pub(crate) glyphs: Option<String>,
    /// Layer programs in document order.
    pub(crate) layers: CompiledLayers,
    /// Initial values declared in the style's global state.
    pub(crate) global_state: crate::GlobalState,
}

/// Owned contents of a consumed [`Document`]. Moving the resources avoids
/// copying inline source data. Group indices refer to the original layer order.
#[derive(Debug)]
#[non_exhaustive]
pub struct DocumentParts {
    /// Global lighting, including defaults when the section is present.
    pub light: Option<RootProperties<Light>>,
    /// Sky colors and atmospheric blending.
    pub sky: Option<RootProperties<Sky>>,
    /// Raster DEM source name and exaggeration.
    pub terrain: Option<RootProperties<Terrain>>,
    /// Projection name or transition state.
    pub projection: Option<RootProperties<Projection>>,
    /// Source declarations in their original order.
    pub sources: Vec<(String, Source)>,
    /// Sprite atlases declared by this style.
    pub sprites: Vec<Sprite>,
    /// Template used to request font glyph ranges.
    pub glyphs: Option<String>,
    /// Layer programs in document order.
    pub layers: CompiledLayers,
    /// Initial values declared in the style's global state.
    pub global_state: crate::GlobalState,
}

// Compile expressions from borrowed source declarations before moving inline
// GeoJSON data into the document. Validation and assembly share the programs.
fn geojson_options(
    style: &J,
    state: &Arc<Object>,
    mut report: impl FnMut(&str, String, String),
) -> HashMap<String, crate::source::GeoJsonOptions> {
    style["sources"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, source)| source["type"] == "geojson")
        .map(|(id, source)| {
            let options = crate::source::GeoJsonOptions::compile(source, Some(state), &mut |path, message| {
                report(id, path, message)
            });
            (id.clone(), options)
        })
        .collect()
}

struct CompiledStyle {
    geojson: HashMap<String, crate::source::GeoJsonOptions>,
    sections: root::Sections,
    layers: CompiledLayers,
    global_state: crate::GlobalState,
}

impl Document {
    /// Global lighting, including defaults when the section is present.
    pub fn light(&self) -> Option<&RootProperties<Light>> {
        self.light.as_ref()
    }

    /// Sky colors and atmospheric blending.
    pub fn sky(&self) -> Option<&RootProperties<Sky>> {
        self.sky.as_ref()
    }

    /// Raster DEM source name and exaggeration.
    pub fn terrain(&self) -> Option<&RootProperties<Terrain>> {
        self.terrain.as_ref()
    }

    /// Projection name or transition state.
    pub fn projection(&self) -> Option<&RootProperties<Projection>> {
        self.projection.as_ref()
    }

    /// Source declarations in their original order.
    pub fn sources(&self) -> &[(String, Source)] {
        &self.sources
    }

    /// Sprite atlases declared by this style.
    pub fn sprites(&self) -> &[Sprite] {
        &self.sprites
    }

    /// Template used to request font glyph ranges.
    pub fn glyphs(&self) -> Option<&str> {
        self.glyphs.as_deref()
    }

    /// Layer programs in document order.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// State bound at compilation. Use [`IncrementalCompiler::update`] to change it.
    pub fn global_state(&self) -> &crate::GlobalState {
        &self.global_state
    }

    /// Transfer ownership of all resources and layer programs without cloning.
    pub fn into_parts(self) -> DocumentParts {
        DocumentParts {
            light: self.light,
            sky: self.sky,
            terrain: self.terrain,
            projection: self.projection,
            sources: self.sources,
            sprites: self.sprites,
            glyphs: self.glyphs,
            layers: self.layers,
            global_state: self.global_state,
        }
    }

    /// Compile with defaults for invalid properties and no filter for invalid filters.
    /// Skips validation. Use [`Self::parse`] to reject invalid styles.
    pub fn parse_lenient(style: J) -> Document {
        let compiler = StyleCompiler::new(&style);
        let compiled = CompiledStyle {
            geojson: geojson_options(&style, &compiler.global_state().0, |_, _, _| {}),
            sections: root::sections(&style, &compiler.global_state().0, &mut |_, _, _| {}),
            layers: compiler.compile(),
            global_state: compiler.global_state().clone(),
        };
        Self::assemble(style, compiled)
    }

    /// Validate and compile a complete style using the same checks as [`validate`].
    /// On error, return all diagnostics, including warnings. Warnings alone are accepted.
    ///
    /// Use [`StyleCompiler::compile`] to compile only the layers without validating the full document.
    #[doc(alias = "compile_style")]
    pub fn parse(style: J) -> Result<Document, crate::Errors<Diagnostic>> {
        let (compiled, diagnostics) = validation::check(&style, false);
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            return Err(diagnostics.into());
        }
        Ok(Self::assemble(style, compiled))
    }

    /// Return the same document as [`Self::parse_lenient`] and the same findings as [`validate`]
    /// in a single compilation. The document uses fallbacks even when errors are present.
    pub fn parse_with_diagnostics(style: J) -> (Document, Vec<Diagnostic>) {
        let (compiled, diagnostics) = validation::check(&style, false);
        (Self::assemble(style, compiled), diagnostics)
    }

    fn assemble(mut style: J, mut compiled: CompiledStyle) -> Document {
        let sources = match style.get_mut("sources").map(J::take) {
            Some(J::Object(o)) => o
                .into_iter()
                .map(|(id, mut src)| {
                    let source = match compiled.geojson.remove(&id) {
                        Some(options) => Source::GeoJson(crate::source::GeoJsonSource {
                            data: src.get_mut("data").map(J::take).unwrap_or_default(),
                            options,
                        }),
                        None => Source::from_json(src),
                    };
                    (id, source)
                })
                .collect(),
            _ => Vec::new(),
        };
        let root::Sections { light, sky, terrain, projection } = compiled.sections;
        Document {
            light,
            sky,
            terrain,
            projection,
            sources,
            sprites: Sprite::parse_list(&style["sprite"]),
            glyphs: style["glyphs"].as_str().map(String::from),
            layers: compiled.layers,
            global_state: compiled.global_state,
        }
    }
}

/// Base URL and identifier for a sprite atlas. A bare URL declares the default atlas.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Sprite {
    /// Atlas identifier used to qualify image names.
    pub id: String,
    /// Sprite base URL without a file extension.
    pub url: String,
}

impl Sprite {
    fn parse_list(sprite: &J) -> Vec<Sprite> {
        match sprite {
            J::String(url) => vec![Sprite { id: "default".into(), url: url.clone() }],
            J::Array(a) => a
                .iter()
                .filter_map(|s| Some(Sprite { id: s["id"].as_str()?.into(), url: s["url"].as_str()?.into() }))
                .collect(),
            _ => vec![],
        }
    }
}

/// Compiled layer declaration after reference resolution.
///
/// ```compile_fail
/// fn change_filter(layer: &mut ml_style_eval::style::Layer) {
///     layer.filter = None;
/// }
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct Layer {
    pub(crate) id: String,
    /// Layer kind, including names outside the built-in property table.
    pub(crate) ty: LayerType,
    pub(crate) source: Option<String>,
    pub(crate) source_layer: Option<String>,
    /// Inclusive lower zoom and exclusive upper zoom. Missing limits are unbounded.
    pub(crate) min_zoom: f64,
    pub(crate) max_zoom: f64,
    /// `None` when missing or invalid; [`crate::compile_filter`] tells why it is invalid.
    pub(crate) filter: Option<Arc<Expression>>,
    pub(crate) layout: PropertyMap<Layout>,
    pub(crate) paint: PropertyMap<Paint>,
    /// Whether evaluation requires the coordinates of the current feature.
    pub(crate) needs_geometry: bool,
    /// A filter or property failed to compile, or the layer type lacks a reference table.
    /// Static analysis cannot rule out additional feature property reads in this case.
    pub(crate) has_uncompiled_inputs: bool,
    /// First layer with an equivalent layout declaration and feature selection.
    /// The comparison uses the original type, source, source layer, filter and layout.
    pub(crate) layout_group_index: usize,
    /// First equivalent layout with the same zoom limits. This adds the zoom range
    /// comparison used for MapLibre layout grouping.
    pub(crate) layout_zoom_group_index: usize,
}

impl Layer {
    /// Unique identifier from the style declaration.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Layer kind, including names outside the built-in property table.
    pub fn layer_type(&self) -> &LayerType {
        &self.ty
    }

    /// Source identifier, if present.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// Source layer within a vector tile.
    pub fn source_layer(&self) -> Option<&str> {
        self.source_layer.as_deref()
    }

    /// Inclusive lower zoom bound.
    pub fn min_zoom(&self) -> f64 {
        self.min_zoom
    }

    /// Exclusive upper zoom bound.
    pub fn max_zoom(&self) -> f64 {
        self.max_zoom
    }

    /// `None` when missing or invalid; [`crate::compile_filter`] tells why it is invalid.
    pub fn filter(&self) -> Option<&Arc<Expression>> {
        self.filter.as_ref()
    }

    /// Layout values and their declaration status.
    pub fn layout_properties(&self) -> &PropertyMap<Layout> {
        &self.layout
    }

    /// Paint values and their declaration status.
    pub fn paint_properties(&self) -> &PropertyMap<Paint> {
        &self.paint
    }

    /// Whether evaluation requires the coordinates of the current feature.
    pub fn needs_geometry(&self) -> bool {
        self.needs_geometry
    }

    /// A filter or property failed to compile, or the layer type lacks a reference table.
    /// Static analysis cannot rule out additional feature property reads in this case.
    pub fn has_uncompiled_inputs(&self) -> bool {
        self.has_uncompiled_inputs
    }

    /// Index of the first matching layout in the original compiled layer order.
    pub fn layout_group_index(&self) -> usize {
        self.layout_group_index
    }

    /// Index of the first matching layout and zoom range in the original compiled layer order.
    pub fn layout_zoom_group_index(&self) -> usize {
        self.layout_zoom_group_index
    }

    /// Look up a paint property, including its default.
    ///
    /// # Panics
    /// Panics if the property is unavailable. For dynamic keys, call
    /// [`PropertyMap::get`] on [`Self::paint_properties`] instead.
    pub fn paint<'n>(&self, name: impl PropertyName<'n, Paint>) -> &PropValue {
        &self.paint[name]
    }

    /// Look up a layout property, including its default.
    ///
    /// # Panics
    /// Panics if the property is unavailable. For dynamic keys, call
    /// [`PropertyMap::get`] on [`Self::layout_properties`] instead.
    pub fn layout<'n>(&self, name: impl PropertyName<'n, Layout>) -> &PropValue {
        &self.layout[name]
    }

    /// Check the layer's zoom limits and evaluated visibility setting.
    /// The context supplies overrides only for layers compiled with
    /// [`StyleCompiler::with_dynamic_global_state`].
    pub fn is_hidden(&self, ctx: &crate::EvalCtx) -> bool {
        let zoom = ctx.globals.zoom;
        if zoom < self.min_zoom || zoom >= self.max_zoom {
            return true;
        }
        let Some(visibility) = self.layout.get(Layout::Visibility) else { return false };
        matches!(visibility.evaluate(ctx), Value::String(s) if values::Visibility::parse(&s) == Some(values::Visibility::None))
    }
}

pub(crate) trait Builtin: Key {
    const KIND: &'static str;
    const IDS: &'static [&'static [u8]];
}

#[cfg(feature = "archive")]
mod wire_schema {
    use super::*;
    use crate::archive::{Reader, Result, Wire, Writer};
    record!(Document { light, sky, terrain, projection, sources, sprites, glyphs, layers, global_state });

    record!(Sprite { id, url });

    record!(Layer {
        id,
        ty,
        source,
        source_layer,
        min_zoom,
        max_zoom,
        filter,
        layout,
        paint,
        needs_geometry,
        has_uncompiled_inputs,
        layout_group_index,
        layout_zoom_group_index
    });

    impl Document {
        pub(crate) fn valid(&self) -> bool {
            self.layers.iter().enumerate().all(|(i, l)| {
                let ty = l.ty.index();
                l.layout_group_index <= i && l.layout_zoom_group_index <= i && l.layout.valid(ty) && l.paint.valid(ty)
            })
        }
    }
    impl Wire for CompiledLayers {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(&self.0.len())?;
            for l in &self.0 {
                w.put(l)?
            }
            Ok(())
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            let n = r.count::<Layer>()?;
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(r.get()?)
            }
            Ok(Self(v))
        }
    }
    impl Wire for LayerType {
        fn put(&self, w: &mut Writer) -> Result<()> {
            w.put(&self.name().to_owned())
        }
        fn get(r: &mut Reader<'_>) -> Result<Self> {
            Ok(Self::parse(&r.get::<String>()?))
        }
    }
}
