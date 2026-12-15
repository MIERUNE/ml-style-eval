//! Static analysis of feature property reads on the compiled tree.

use crate::property::PropertyRepr;
use crate::style::{Document, Layer, Layout, token_ranges};
use crate::{Dependencies, Expr, Expression, Node, PropValue, Value};
use std::{collections::BTreeSet, ops::Range, sync::Arc};

/// Feature properties that evaluation may read. The analysis visits all branches and
/// `let` bindings. It does not include feature IDs, geometry or feature state.
///
/// ```
/// use ml_style_eval::{analysis::PropertyKeys, compile_filter};
/// use serde_json::json;
///
/// let filter = compile_filter(&json!(["==", "class", "primary"]), None).unwrap();
/// assert_eq!(filter.property_keys(), PropertyKeys::Known(["class".into()].into()));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertyKeys {
    /// A sorted set of possible keys. An empty set means no feature properties are needed.
    Known(BTreeSet<String>),
    /// The keys cannot be bounded statically. Retain every feature property.
    All,
}

impl PropertyKeys {
    /// Whether `key` may be needed. Always true for [`Self::All`].
    pub fn contains(&self, key: &str) -> bool {
        match self {
            Self::Known(keys) => keys.contains(key),
            Self::All => true,
        }
    }

    fn collect(visit: impl FnOnce(&mut BTreeSet<String>) -> Option<()>) -> Self {
        let mut keys = BTreeSet::new();
        match visit(&mut keys) {
            Some(()) => Self::Known(keys),
            None => Self::All,
        }
    }

    /// Union of the keys needed by the supplied style layers. Stops at the first [`Self::All`].
    pub fn for_layers<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> Self {
        Self::collect(|keys| layers.into_iter().try_for_each(|layer| layer.collect_keys(keys)))
    }
}

impl Expression {
    /// Feature properties read by this expression or filter, including legacy filters.
    /// A computed key or `["properties"]` requires [`PropertyKeys::All`]. An explicit
    /// object argument to `get` or `has` is traversed for its own feature reads.
    pub fn property_keys(&self) -> PropertyKeys {
        PropertyKeys::collect(|keys| self.collect_keys(keys))
    }

    fn collect_keys(&self, keys: &mut BTreeSet<String>) -> Option<()> {
        self.visit_property_keys(&mut |key| {
            keys.insert(key.to_string());
        })
    }

    // Keep filter_inputs' borrowed key storage and traversal order. No set is built
    // when a renderer only needs the inputs for filter memoization.
    pub(super) fn visit_property_keys(&self, add: &mut impl FnMut(&Arc<str>)) -> Option<()> {
        self.visit_inputs(add, &mut |_| {})
    }

    pub(super) fn visit_inputs(
        &self,
        add: &mut impl FnMut(&Arc<str>),
        observe: &mut impl FnMut(Dependencies),
    ) -> Option<()> {
        fn visit(e: &Expr, add: &mut impl FnMut(&Arc<str>), observe: &mut impl FnMut(Dependencies)) -> Option<()> {
            let deps = Dependencies::direct(e);
            observe(deps);
            if deps.contains(Dependencies::FEATURE_PROPERTIES) {
                let Node::Compound { args, .. } = &e.node else { return None };
                let Node::Literal(Value::String(key)) = &args.first()?.node else { return None };
                add(key);
            }
            e.try_each_child(|child| visit(child, add, observe))
        }
        if self.dependencies().contains(Dependencies::FEATURE_PROPERTIES) {
            visit(&self.expr, add, observe)?;
        }
        Some(())
    }
}

impl PropValue {
    /// Feature properties read when evaluating the value, including legacy functions.
    /// Use [`Layer::property_keys`] to include subsequent text and icon token substitution.
    pub fn property_keys(&self) -> PropertyKeys {
        PropertyKeys::collect(|keys| self.collect_keys(keys))
    }

    fn collect_keys(&self, keys: &mut BTreeSet<String>) -> Option<()> {
        match &self.0 {
            PropertyRepr::Constant(_) => {}
            PropertyRepr::Expr(expr) => expr.collect_keys(keys)?,
            PropertyRepr::Function(f) if !self.is_feature_constant() => {
                keys.insert(f.property()?.to_owned());
            }
            PropertyRepr::Function(_) => {}
        }
        Some(())
    }

    fn collect_tokens(&self, keys: &mut BTreeSet<String>) -> Option<()> {
        let mut scan = |text: &str| keys.extend(token_ranges(text).map(|key| text[key].to_owned()));
        let mut value = |v: &Value| match v {
            Value::String(s) => scan(s),
            Value::Formatted(f) => f.sections.iter().for_each(|section| scan(&section.text)),
            Value::Null => {}
            _ => scan(&v.to_js_string()),
        };
        match &self.0 {
            PropertyRepr::Constant(v) => value(v),
            PropertyRepr::Function(f) => f.camera_outputs().for_each(value),
            // A custom reference table may supply an expression as a default template.
            PropertyRepr::Expr(_) => return None,
        }
        Some(())
    }
}

impl Layer {
    /// Union of filter, layout and paint reads, including `{name}` substitutions in
    /// `text-field` and `icon-image`. Uncompiled declarations require [`PropertyKeys::All`].
    pub fn property_keys(&self) -> PropertyKeys {
        PropertyKeys::collect(|keys| self.collect_keys(keys))
    }

    fn collect_keys(&self, keys: &mut BTreeSet<String>) -> Option<()> {
        if self.has_uncompiled_inputs {
            return None;
        }
        if let Some(filter) = &self.filter {
            filter.collect_keys(keys)?;
        }
        for value in self.layout.values().chain(self.paint.values()) {
            value.collect_keys(keys)?;
        }
        for key in [Layout::TextField, Layout::IconImage] {
            if let Some(value) = self.layout.get(key)
                && self.layout.resolves_tokens(key)
            {
                value.collect_tokens(keys)?;
            }
        }
        Some(())
    }
}

impl Document {
    /// Keys read by layers for this exact source and source layer over a half-open
    /// range of **style** zooms. Pass `None` for layers without `source-layer`.
    /// Includes all branches of intersecting layers regardless of visibility.
    /// See [`Self::filtered_property_keys`] to also rule out impossible filters.
    ///
    /// This covers layer evaluation only. Retain any keys used by source processing
    /// (such as `promoteId`, GeoJSON filters or clustering) and by the host separately.
    pub fn property_keys(&self, source: &str, source_layer: Option<&str>, zooms: Range<f64>) -> PropertyKeys {
        PropertyKeys::for_layers(self.source_layers(source, source_layer, zooms))
    }

    /// Like [`Self::property_keys`], skipping layers whose filters cannot pass.
    /// Pass `None` when filter and display zoom are identical. Otherwise provide
    /// the half-open range of all possible filter zooms, including overzoom.
    /// Retains all potential reads of each remaining layer.
    pub fn filtered_property_keys(
        &self,
        source: &str,
        source_layer: Option<&str>,
        display_zooms: Range<f64>,
        filter_zooms: Option<Range<f64>>,
    ) -> PropertyKeys {
        if filter_zooms.as_ref().is_some_and(Range::is_empty) {
            return PropertyKeys::Known(BTreeSet::new());
        }
        let layers = self.source_layers(source, source_layer, display_zooms.clone());
        PropertyKeys::for_layers(layers.filter(|layer| {
            if let Some(range) = &filter_zooms {
                return !layer.constraints_at_filter_zooms(range.clone()).is_impossible();
            }
            !layer.filter_constraints(display_zooms.clone()).is_impossible()
        }))
    }

    fn source_layers<'a>(
        &'a self,
        source: &'a str,
        source_layer: Option<&'a str>,
        zooms: Range<f64>,
    ) -> impl Iterator<Item = &'a Layer> {
        self.layers.iter().filter(move |layer| {
            layer.source.as_deref() == Some(source)
                && layer.source_layer.as_deref() == source_layer
                && layer.minzoom.max(zooms.start) < layer.maxzoom.min(zooms.end)
        })
    }
}
