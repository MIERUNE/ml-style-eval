//! Keep filter-dependent paint programs private to a successful selection.

use super::{
    Builtin, Key, Layer, Paint, optimize,
    programs::{Declaration, Programs},
};
use crate::{EvalCtx, Node, PropValue, Value};
use serde_json::Value as J;

/// A layer and its optional paint specializations, built by
/// [`StyleCompiler::compile_filtered`](super::StyleCompiler::compile_filtered).
pub struct FilteredLayer {
    layer: Layer,
    overrides: Vec<(Paint, PropValue)>,
}

// Keep the temporary JSON alive only while Programs borrows its syntax keys.
#[derive(Default)]
pub(super) struct Specializations(Vec<(usize, Paint, u8, J)>);

impl Specializations {
    pub(super) fn collect(&mut self, i: usize, layer: &Layer, paint: &J) {
        let (Some(filter), Some(index), Some(entries)) = (&layer.filter, layer.ty.index(), paint.as_object()) else {
            return;
        };
        let mut constraints = None;
        for (name, input) in entries {
            let Some(key) = Paint::from_name(name) else { continue };
            let Some(PropValue::Expr(original)) = layer.paint.get(key) else { continue };
            if !original.dependencies().contains(crate::Dependencies::FEATURE_PROPERTIES)
                || !optimize::contains_match(input)
            {
                continue;
            }
            let facts = constraints.get_or_insert_with(|| filter.filter_constraints(f64::NEG_INFINITY..f64::INFINITY));
            if facts.is_impossible() {
                break;
            }
            if let Some((pruned, _)) = optimize::prune_validated(input, facts) {
                self.0.push((i, key, Paint::IDS[index][key.slot()], pruned));
            }
        }
    }

    pub(super) fn compile(self, layers: Vec<Layer>) -> Vec<FilteredLayer> {
        let mut layers: Vec<_> =
            layers.into_iter().map(|layer| FilteredLayer { layer, overrides: Vec::new() }).collect();
        let mut programs = Programs::default();
        for (i, key, id, input) in &self.0 {
            let layer = &mut layers[*i];
            let PropValue::Expr(original) = layer.layer.paint(*key) else { unreachable!() };
            let spec = &crate::keys::SPECS[*id as usize];
            let Ok(expr) = programs.get(Declaration::Builtin(*id), input, || {
                crate::compile_expression(input, spec, original.global_state.clone(), true)
            }) else {
                continue;
            };
            let value = match &expr.expr.node {
                Node::Literal(value) => PropValue::Constant(expr.with_default(Ok(value.clone()))),
                _ => PropValue::Expr(expr),
            };
            layer.overrides.push((*key, value));
        }
        layers
    }
}

impl FilteredLayer {
    pub(super) fn specialized(&self, key: Paint) -> Option<&PropValue> {
        self.overrides.iter().find(|(k, _)| *k == key).map(|(_, p)| p).or_else(|| self.layer.paint.get(key))
    }

    /// The original layer, valid even for features rejected by the filter.
    pub fn layer(&self) -> &Layer {
        &self.layer
    }

    /// Test the filter once. The resulting paint evaluator borrows the same
    /// feature and context. Visibility and layer zoom limits remain caller checks.
    ///
    /// ```
    /// use ml_style_eval::{EvalCtx, Feature, Properties, Value, style::{Paint, StyleCompiler}};
    /// use serde_json::json;
    /// let style = json!({"layers":[{"type":"line","filter":["==",["get","class"],"road"],
    ///     "paint":{"line-width":["match",["get","class"],"road",6,1]}}]});
    /// let layers = StyleCompiler::new(&style).compile_filtered();
    /// let feature = Feature {
    ///     properties: Properties::Object(std::sync::Arc::new(
    ///         [("class".into(), Value::str("road"))].into_iter().collect()
    ///     )),
    ///     ..Default::default()
    /// };
    /// let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
    /// let mut paint = layers[0].select(&mut ctx).unwrap();
    /// assert_eq!(paint.evaluate(Paint::LineWidth).unwrap().as_f64(), Some(6.));
    /// ```
    pub fn select<'a, 'f>(&'a self, ctx: &'a mut EvalCtx<'f>) -> Option<MatchedPaint<'a, 'f>> {
        if self.layer.filter.as_ref().is_some_and(|filter| !filter.evaluate(ctx).truthy()) {
            return None;
        }
        let overrides = if ctx.globals.zoom.is_finite() { self.overrides.as_slice() } else { &[] };
        Some(MatchedPaint { layer: &self.layer, overrides, ctx })
    }
}

/// Paint evaluation restricted to the context that passed [`FilteredLayer::select`].
pub struct MatchedPaint<'a, 'f> {
    layer: &'a Layer,
    overrides: &'a [(Paint, PropValue)],
    ctx: &'a mut EvalCtx<'f>,
}

impl MatchedPaint<'_, '_> {
    /// Evaluate a paint property with the layer's normal default handling.
    /// Returns `None` if the property is unavailable on this layer.
    pub fn evaluate(&mut self, key: Paint) -> Option<Value> {
        let property =
            self.overrides.iter().find(|(k, _)| *k == key).map(|(_, p)| p).or_else(|| self.layer.paint.get(key))?;
        Some(property.evaluate(self.ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Feature, Properties, style::StyleCompiler};
    use serde_json::json;

    fn feature(class: &str) -> Feature {
        let Value::Object(props) = Value::from_json(&json!({"class":class})) else { unreachable!() };
        Feature { properties: Properties::Object(props), ..Default::default() }
    }

    #[test]
    fn changing_the_filter_keeps_the_original_and_previous_plan_valid() {
        let mut style = json!({"layers":[{"type":"line","filter":["==","class","road"],"paint":{
            "line-width":["match",["get","class"],"road",6,"path",2,1]
        }}]});
        let before = style.clone();
        let roads = StyleCompiler::new(&style).compile_filtered();
        assert_eq!(style, before);
        assert!(matches!(roads[0].overrides.as_slice(), [(Paint::LineWidth, PropValue::Constant(Value::Number(6.)))]));
        style["layers"][0]["filter"][2] = json!("path");
        let paths = StyleCompiler::new(&style).compile_filtered();
        let path = feature("path");
        let mut ctx = EvalCtx { feature: Some(&path), ..Default::default() };
        assert!(roads[0].select(&mut ctx).is_none());
        let PropValue::Expr(original) = roads[0].layer().paint(Paint::LineWidth) else { panic!() };
        assert_eq!(original.evaluate(&mut ctx).as_f64(), Some(2.));
        let mut paint = paths[0].select(&mut ctx).unwrap();
        assert_eq!(paint.evaluate(Paint::LineWidth).unwrap().as_f64(), Some(2.));
        assert_eq!(paint.evaluate(Paint::LineOpacity).unwrap().as_f64(), Some(1.));
        assert!(paint.evaluate(Paint::FillOpacity).is_none());
    }

    #[test]
    fn identical_specializations_share_a_program() {
        let width = json!(["+", ["number", ["get", "n"]], ["match", ["get", "class"], "road", 2, 0]]);
        let style = json!({"layers":[
            {"type":"line","filter":["==","class","road"],"paint":{"line-width":width}},
            {"type":"line","filter":["==","class","road"],"paint":{"line-width":width}},
            {"type":"line","filter":["==","class","path"],"paint":{"line-width":width}}
        ]});
        let layers = StyleCompiler::new(&style).compile_filtered();
        let program = |i: usize| {
            let PropValue::Expr(e) = &layers[i].overrides[0].1 else { panic!() };
            std::sync::Arc::as_ptr(e)
        };
        assert_eq!(program(0), program(1));
        assert_ne!(program(0), program(2));
    }

    #[test]
    fn inherited_filter_specializes_only_the_matching_layer() {
        let width = json!([
            "interpolate",
            ["linear"],
            ["zoom"],
            0,
            ["match", ["get", "class"], "road", 1, "path", 2, 0],
            10,
            8
        ]);
        let style = json!({"layers":[
            {"id":"parent","type":"line","filter":["==",["get","class"],"road"]},
            {"ref":"parent","paint":{"line-width":width}},
            {"type":"line","paint":{"line-width":width}},
            {"type":"line","filter":["=="],"paint":{"line-width":width}}
        ]});
        let layers = StyleCompiler::new(&style).compile_filtered();
        assert_eq!(layers[1].overrides.len(), 1);
        assert!(layers[2].overrides.is_empty() && layers[3].overrides.is_empty());
        let road = feature("road");
        let mut ctx = EvalCtx { feature: Some(&road), ..Default::default() };
        for zoom in [0., 3.75, 10., 12., f64::NAN] {
            ctx.globals.zoom = zoom;
            let PropValue::Expr(original) = layers[1].layer().paint(Paint::LineWidth) else { panic!() };
            let expected = original.evaluate(&mut ctx);
            let mut paint = layers[1].select(&mut ctx).unwrap();
            assert_eq!(paint.overrides.is_empty(), zoom.is_nan());
            assert!(paint.evaluate(Paint::LineWidth).unwrap().strict_eq(&expected));
        }
    }
}
