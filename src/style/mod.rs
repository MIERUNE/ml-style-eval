//! Read layer, source and resource declarations from MapLibre style JSON.
//! The resulting layers contain the filter and property programs used for evaluation.

mod analysis;
mod batch;
mod compiler;
mod filtered;
mod incremental;
mod migrate;
mod optimize;
mod prepared;
mod programs;
mod properties;
pub(crate) mod root;
#[cfg(test)]
mod tests;
mod tokens;
mod validation;

pub use crate::keys::{LayerType, Layout, Light, Paint, Projection, Sky, Terrain, values};
pub use analysis::{SourceRequirements, StyleRequirements};
pub use batch::{LayerPlan, LayerScan, Property, PropertyPlan, PropertyScan};
pub use compiler::{LayerDiagnostic, StyleCompiler};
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
use serde_json::Value as J;
use std::sync::Arc;

// Look up the original definition once per ref. Do not follow ref chains.
// Duplicate IDs use the last definition, including forward references.
#[derive(Default)]
struct LayerRefs<'a>(HashMap<&'a str, &'a J>);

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
    parent.and_then(|p| p.get(key)).or_else(|| layer.get(key))
}

/// A parsed style and the resources and layer programs it describes.
#[derive(Debug)]
#[non_exhaustive]
pub struct Document {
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
    pub layers: Vec<Layer>,
    /// Initial values declared in the style's global state.
    pub global_state: Arc<Object>,
}

struct CompiledStyle {
    sections: root::Sections,
    layers: Vec<Layer>,
    global_state: Arc<Object>,
}

impl Document {
    /// Compile with defaults for invalid properties and no filter for invalid filters.
    /// Use [`Self::try_parse`] to reject validation errors.
    pub fn parse(style: J) -> Document {
        let compiler = StyleCompiler::new(&style);
        let compiled = CompiledStyle {
            sections: root::sections(&style, &mut |_, _, _| {}),
            layers: compiler.compile(),
            global_state: compiler.global_state().clone(),
        };
        Self::assemble(style, compiled)
    }

    /// Run [`validate`] and reuse the compiled layers and root properties.
    /// On error, return all diagnostics, including warnings. Warnings alone are accepted.
    pub fn try_parse(style: J) -> Result<Document, crate::Errors<Diagnostic>> {
        let (compiled, diagnostics) = validation::check(&style, false);
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            return Err(diagnostics.into());
        }
        Ok(Self::assemble(style, compiled))
    }

    /// Return the same document as [`Self::parse`] and the same findings as [`validate`]
    /// in a single compilation. The document uses fallbacks even when errors are present.
    pub fn parse_with_diagnostics(style: J) -> (Document, Vec<Diagnostic>) {
        let (compiled, diagnostics) = validation::check(&style, false);
        (Self::assemble(style, compiled), diagnostics)
    }

    fn assemble(mut style: J, compiled: CompiledStyle) -> Document {
        let sources = match style.get_mut("sources").map(J::take) {
            Some(J::Object(o)) => o.into_iter().map(|(id, src)| (id, Source::parse(src))).collect(),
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
pub struct Sprite {
    pub id: String,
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
#[derive(Debug)]
#[non_exhaustive]
pub struct Layer {
    pub id: String,
    /// Layer kind, including names outside the built-in property table.
    pub ty: LayerType,
    pub source: Option<String>,
    pub source_layer: Option<String>,
    /// Inclusive lower zoom and exclusive upper zoom. Missing limits are unbounded.
    pub minzoom: f64,
    pub maxzoom: f64,
    /// `None` when missing or invalid; [`crate::compile_filter`] tells why it is invalid.
    pub filter: Option<Arc<Expression>>,
    pub layout: PropertyMap<Layout>,
    pub paint: PropertyMap<Paint>,
    /// Whether evaluation requires the coordinates of the current feature.
    pub needs_geometry: bool,
    /// A filter or property failed to compile, or the layer type lacks a reference table.
    /// Static analysis cannot rule out additional feature property reads in this case.
    pub has_uncompiled_inputs: bool,
    /// First layer with an equivalent layout declaration and feature selection.
    /// The comparison uses the original type, source, source layer, filter and layout.
    pub same_layout: usize,
    /// First equivalent layout with the same zoom limits. This adds the zoom range
    /// comparison used for MapLibre layout grouping.
    pub same_ref: usize,
}

impl Layer {
    pub fn paint<'n>(&self, name: impl PropertyName<'n, Paint>) -> &PropValue {
        &self.paint[name]
    }

    pub fn layout<'n>(&self, name: impl PropertyName<'n, Layout>) -> &PropValue {
        &self.layout[name]
    }

    /// Check the layer's zoom limits and evaluated visibility setting.
    pub fn is_hidden(&self, zoom: f64, global_state: &Arc<Object>) -> bool {
        if zoom < self.minzoom || zoom >= self.maxzoom {
            return true;
        }
        matches!(self.layout.get(Layout::Visibility).map(|v| v.eval(zoom, None, None, global_state)), Some(Value::String(s)) if values::Visibility::parse(&s) == Some(values::Visibility::None))
    }
}

pub(crate) trait Builtin: Key {
    const KIND: &'static str;
    const IDS: &'static [&'static [u8]];
}
