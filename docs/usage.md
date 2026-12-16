# Evaluating styles

## Compile a filter

Use `compile_filter` for a layer's `filter` field. It detects legacy syntax using
the same rules as MapLibre GL JS. For example, `["==", "class", "class"]` tests
whether the feature's `class` property equals the string `"class"`.
Use `compile_filter_expression` to force expression syntax. It reads both operands
as string literals, so the same input is always true.

## Choose a plan

Use `ml_style_eval::plan` for repeated evaluation. Share a plan across workers and
create one scan per worker. Choose `FilterPlan` for boolean decisions,
`PropertyPlan` for selected values, or `LayerPlan` for properties of matching layers.
`Expression::explain()` returns `analysis::ExpressionInfo`. Its `ExecutionPath`
is the static plan (`Constant`, `Compiled` or `Interpreted`) before runtime
fallbacks, zoom specialization and caching. A compiled expression can still fall
back to the interpreter for some inputs.

## Evaluate expressions at a fixed zoom

`Globals::default()`, `EvalCtx::default()` and `EvalCtx::new(&feature)` use zoom 0.
Use `EvalCtx::at_zoom(z).with_feature(&feature)` to specify the camera zoom.
Pass `f64::NAN` only when the zoom is unspecified.

When evaluating many features at one zoom, call `let prepared = expression.prepare_zoom(zoom);` once and reuse `prepared.evaluate(&ctx)`. Keep setting `ctx.globals.zoom` to the actual zoom. For supported composite expressions the compiler selects active steps and precomputes numeric interpolation factors. A different zoom uses the original expression. Preparing a program has a cost, so measure setup separately for small batches.

When the zoom changes, call `prepare_zoom` on the same expression again. Supported `step` and numeric `interpolate` expressions compile each visited stop interval once. For interpolation, each handle stores its own factor. Programs stay with the expression and can be reused when returning to a previous interval. Memory use grows with the number of visited intervals. Expressions that also read zoom in their outputs use the existing per-zoom path.

For zoom color curves with compatible `match` or `case` branches, prepared handles share one program that selects a color by feature attributes. Each handle stores the colors interpolated at its own zoom.

Use `Expression::try_evaluate` for runtime errors and `Expression::evaluate` for fallback values. Inspect `is_feature_constant`, `is_zoom_constant` and `needs_geometry` when planning evaluation. Other inputs such as feature state and available images can also affect results.

`PropValue`, `PreparedProperty` and `PreparedPropertyScan` also provide `try_evaluate`. They return expression errors directly. A legacy function that selects its own default returns that value in `Ok`.

When supplying a property specification to `compile_expression` or `compile_property_expression`, keep numeric defaults and numeric array elements within the inclusive `minimum` and `maximum` bounds. Errors point to `default` or the offending array element.

For multiple layers, `Document::prepare_zoom` specializes each shared composite expression once across filters, paint, and layout. Resolve the handles outside the feature loop. For a single expression, `Expression::prepare_zoom` avoids scanning the other layers.

```rust
use ml_style_eval::{EvalCtx, Feature, Object, Properties, Value, style::{Document, Paint}};
use serde_json::json;

let doc = Document::parse(json!({"version": 8,
    "sources": {"map": {"type": "vector", "url": "local://tilejson"}},
    "layers": [{
    "id": "roads", "type": "line", "source": "map", "source-layer": "road",
    "filter": ["==", ["get", "class"], "primary"],
    "paint": {"line-width": ["interpolate", ["linear"], ["zoom"], 10, 1, 14, ["get", "width"]]}
}]})).unwrap();
let layer = &doc.layers()[0];
let prepared = doc.prepare_zoom(12.);
let filter = prepared.expression(layer.filter().unwrap());
let width = prepared.property(layer.paint(Paint::LineWidth));
let props = Object::from_iter([("class".into(), Value::from("primary")), ("width".into(), Value::Number(5.))]);
let road = Feature::new(Properties::Object(props.into()));
let ctx = EvalCtx::at_zoom(12.).with_feature(&road);
assert!(filter.evaluate(&ctx).is_truthy());
assert_eq!(width.evaluate(&ctx).as_f64(), Some(3.));
```

The prepared handles borrow the original expressions. A different zoom, an unsupported expression, or a non-finite preparation zoom uses ordinary evaluation. Constants and legacy functions retain their original behavior. Source expressions and separately built filter batches and line programs are outside the document's prepared view.

For MVT features, direct `evaluate()` calls can compete for the same program's dictionary cache. The evaluator tries to acquire the lock without waiting. If the mapping is busy, evaluation can fall back to the expression tree.

For zoom color curves with compatible `match` or `case` branches, `Expression::scan()` and `PartialLinePlan::scan()` remember the last zoom and color for each selected branch. Reuse a scan across features at the same zoom to avoid repeated interpolation. A zoom change recomputes each color when its branch is next selected.

Use `PreparedProperty::scan()` or `PreparedExpression::scan()` once per worker. Each scan shares the compiled code and keeps separate dictionary mappings for the specialized and original programs. Switching zooms or tiles does not require creating a new scan.

```rust
use ml_style_eval::{EvalCtx, Feature, style::PreparedProperty};

fn widths(width: &PreparedProperty<'_>, features: &[Feature], zoom: f64) -> Vec<f64> {
    let mut scan = width.scan();
    let mut ctx = EvalCtx::default();
    ctx.globals.zoom = zoom;
    features.iter().map(|feature| {
        ctx.set_feature(feature);
        scan.evaluate(&ctx).as_f64().unwrap()
    }).collect()
}
```

## Inspect evaluation inputs

Use `PropValue::from` to wrap a `Value` or `Expression`. Passing an
`Arc<Expression>` shares the compiled program. The accessors `as_literal()`
and `as_expression()` borrow the underlying value when available. Both can
return `None` for a legacy function. Use `evaluate()` for all three forms.
Use `is_constant()` to check zoom and feature dependence even when the
property is an expression. Use `PropertyMap::declared` to check how a
property was written in the original JSON.

Use `property.evaluate(&ctx)` to supply the same feature state, image lookup, and globals as a prepared property. A constant property may still read the sprite dictionary. `is_input_independent()` checks whether a property or expression requires any external evaluation input.

`Expression::dependencies()` and `PropValue::dependencies()` return a set of inputs collected at compile time. The set includes all branches and let bindings. It excludes global state bound at compilation, including the state defaults supplied by `StyleCompiler`.

```rust
use ml_style_eval::{analysis::Dependencies as D, compile_filter};
use serde_json::json;

let filter = compile_filter(&json!(["==", ["get", "class"], ["global-state", "selected"]]), None).unwrap();
let inputs = filter.dependencies();
assert!(inputs.contains(D::FEATURE_PROPERTIES | D::GLOBAL_STATE));
assert!(!inputs.intersects(D::GEOMETRY | D::FEATURE_ID));
```

`Kind` describes feature and zoom dependence. For example, `line-progress` has `Kind::Constant` and depends on `Dependencies::LINE_PROGRESS`. Check `dependencies().is_empty()` when testing whether evaluation needs external inputs. Spatial predicates require both feature coordinates and a canonical tile ID. The script support flag records a request for host capabilities, which the current evaluator assumes are available.

Symbol layer filters can read `["pitch"]` and `["bearing"]` from `ctx.globals.pitch` and `ctx.globals.bearing` in degrees. Both default to zero. Standalone filters accept both operators. `StyleCompiler` reports an error for other layer types or for paint and layout properties. When caching filter results, include the camera angles indicated by `Dependencies::PITCH` and `Dependencies::BEARING`.

### Supply tile coordinates

For `within` and `distance`, pass the source layer's extent and canonical tile ID to
`Feature::with_tile_geometry`. Both this method and `with_geojson_geometry` bind the tile ID to the coordinates.
`EvalCtx::with_canonical` only supplies a fallback for raw coordinates from `with_geometry`.
An extent of zero is invalid. The builder scales each point in place to an
extent of 8192, preserving fractional values and coordinates outside the tile.
Use `Feature::with_geometry` for coordinates already in those units.
Use `GeometryType::from_mvt(code)` for a tile geometry code. Code zero maps to
`GeometryType::Unknown`. An absent geometry type yields null. GeoJSON input
maps multi-part geometries to the type of their parts.

```rust
use ml_style_eval::{CanonicalTileId, EvalCtx, Feature, GeometryType, compile_expression};
use serde_json::json;
use std::num::NonZeroU32;

let feature = Feature::default()
    .with_geometry_type(GeometryType::Point)
    .with_tile_geometry(vec![vec![[2048., 2048.]]], NonZeroU32::new(4096).unwrap(), CanonicalTileId { z: 0, x: 0, y: 0 });
let ctx = EvalCtx::new(&feature);
let distance = compile_expression(
    &json!(["distance", {"type": "Point", "coordinates": [0, 0]}]),
    &json!({"type": "number"}),
    None,
).unwrap();
assert_eq!(distance.try_evaluate(&ctx).unwrap().as_f64(), Some(0.));
```

### Read source metadata

For a vector source, `TiledSource::promote_id` preserves either a shared property name or a map of names by source layer. Use the vector tile layer name for the lookup. The caller supplies the resulting feature ID to the evaluator. Retain the original ID when the source layer has no override.

```rust
use ml_style_eval::source::Source;
use serde_json::json;

let source = Source::from_json(json!({
    "type": "vector", "url": "tiles.json",
    "promoteId": {"roads": "road_id"}
}));
let ids = source.tiled().unwrap().promote_id.as_ref().unwrap();
assert_eq!(ids.property_for_layer("roads"), Some("road_id"));
assert_eq!(ids.property_for_layer("water"), None);
```

For GeoJSON, `GeoJsonOptions::promote_id` holds the string form only. A source-layer map leaves this option unset.

`TileJson::min_zoom` and `TileJson::max_zoom` preserve fractional zoom levels as `f64`. Callers that select integer tile levels choose how to round these bounds.

`TileJson::encoding` preserves a recognized `TileEncoding::Vector` or `TileEncoding::Dem` value. A non-null style field overrides TileJSON. Missing and unknown names leave the field unset.

For vector sources, `vector_encoding()` returns `VectorEncoding::Mvt` (the default) or `VectorEncoding::Mlt`. The caller supplies the tile decoder. For raster DEM sources, `dem_encoding()` defaults to `DemEncoding::Mapbox`. For `DemEncoding::Custom`, read the coefficients from `TiledSource::dem_factors`.

### Find the feature properties a style reads

`Expression::property_keys()` and `PropValue::property_keys()` inspect compiled expressions, filters and legacy functions on demand. `Layer::property_keys()` also includes paint, layout and token substitution in `text-field` and `icon-image`. Use `PropertyKeys::for_layers` to combine selected layers, or query a document by source, source layer and a half-open range of style zooms.

```rust
use ml_style_eval::{analysis::PropertyKeys, style::Document};
use serde_json::json;

let doc = Document::parse(json!({"version": 8,
    "sources": {"map": {"type": "vector", "url": "local://tilejson"}},
    "layers": [{
    "id": "places", "type": "symbol", "source": "map", "source-layer": "place",
    "filter": ["==", "class", "city"], "layout": {"text-field": "{name}"}
}]})).unwrap();
let keys = doc.property_keys("map", Some("place"), 8.0..12.0);
assert_eq!(keys, PropertyKeys::Known(["class".into(), "name".into()].into()));
```

`Known` includes all possible branches and may be empty. A dynamic key, a whole-object `["properties"]` read or an uncompiled layer declaration yields `All`. A key looked up in an explicit object only counts if evaluating the key or object itself reads feature properties. `keys.contains(name)` is always true for `All`.

These queries cover compiled layer evaluation. Before dropping attributes, check `StyleCompiler::compile_with_diagnostics` for skipped layers and retain any inputs needed for source processing such as `promoteId`, GeoJSON filters, clustering and application-specific lookups. Use the entire range of display zooms where the tile may be reused, including overzoom.

### Check when a filter can match

Use `Expression::filter_constraints` with the half-open range of zooms passed to the filter. `Layer::filter_constraints` also intersects the range with the layer's `min_zoom` and `max_zoom`. Use the layer method when both zooms are the same.

```rust
use ml_style_eval::{Value, compile_filter};
use serde_json::json;

let roads = compile_filter(&json!(["all",
    [">=", ["zoom"], 12],
    ["in", ["get", "class"], ["literal", ["primary", "motorway"]]]
]), None).unwrap();
assert!(roads.filter_constraints(0.0..12.0).is_impossible());
let bounds = roads.filter_constraints(10.0..16.0);
assert_eq!(bounds.zoom_ranges().first(), Some(&(12.0..16.0)));
let classes = bounds.property_values("class").unwrap();
assert!(classes.iter().any(|v| v.strict_eq(&Value::from("primary"))));
assert!(!bounds.property_allows("class", None));
assert!(!bounds.property_allows("class", Some(&Value::from("path"))));
```

The analysis handles direct zoom comparisons, zoom steps, property equality, numeric bounds, presence and array membership, including legacy filters. It combines necessary conditions through `all`, `any`, negation, `case` and `match`. It follows `let` bindings and uses global state bound at compilation. Dynamic keys, collators and unsupported conditions leave the affected input unrestricted. Large sets can widen to unknown. Keep evaluating candidate features because the analysis can lose correlations between properties and zooms.

`property_number_range` gives inclusive numeric bounds. `property_allows` also checks exclusions and distinguishes an absent key (`None`) from a present null (`Some(&Value::Null)`). Use `bounds.may_match(zoom, &feature.properties)` with complete properties to reject impossible candidates before evaluation.

`Document::property_keys` considers display zoom only. To exclude entire layers whose filters cannot pass, use `doc.filtered_property_keys("map", Some("roads"), 8.0..12.0, None)` when the filter uses the display zoom. If the renderer evaluates filters at a separate tile zoom, pass that range as the last argument, for example `Some(14.0..15.0)` for tiles evaluated at zoom 14. Both ranges are half-open. All potential reads of surviving layers are retained.

### Evaluate multiple filters at a known zoom

Use `FilterPlan` when many features share the same set of filters and filter zoom. Select layers for one source layer first. The plan shares ownership of the expressions via `Arc` and can outlive the document. Reuse the plan and the output buffer across features and tiles.

```rust
use ml_style_eval::{EvalCtx, Feature, plan::FilterPlan, Properties, Value, compile_filter};
use serde_json::json;
use std::sync::Arc;

let zoom = 12.0;
let filters = ["primary", "path"].map(|class| {
    Arc::new(compile_filter(&json!(["==", ["get", "class"], class]), None).unwrap())
});
let features = ["path", "primary"].map(|class| {
    let Value::Object(props) = Value::from_json(&json!({"class": class})) else { unreachable!() };
    Feature::new(Properties::Object(props))
});
let plan = FilterPlan::compile(&filters, zoom);
let mut ctx = EvalCtx::default();
ctx.globals.zoom = zoom;

// Allocate a separate scan and output buffer per worker.
let mut scan = plan.scan();
let mut results = vec![false; filters.len()];
for feature in &features {
    ctx.set_feature(feature);
    scan.evaluate(&ctx, &mut results);
    assert_eq!(results.iter().filter(|&&hit| hit).count(), 1);
}

// Or evaluate all features with the same context, one row per feature.
ctx.set_feature(None);
let mut rows = vec![false; features.len() * filters.len()];
plan.evaluate_many(&ctx, &features, &mut rows);
assert_eq!(rows, [false, true, true, false]);
```

For MVT input, `Expression::scan()`, `PreparedExpression::scan()`, `PreparedProperty::scan()`, and `FilterPlan::scan()` keep dictionary mappings local to the caller. Create one scan per worker and reuse it across features. A change of dictionary rebuilds the mapping. For a single evaluation, call `evaluate` directly. `FilterPlan::evaluate_many` and `LineProgram::batch` already use local mappings.

The plan selects active zoom steps before generating batch code. It also uses necessary conditions to skip impossible filters and, when enough filters require distinct values of a property, tests only the matching group and the common filters. `plan.dispatch_key()` reports that property. Dynamic state, unsupported expressions and failed guards use the original evaluation context. `evaluate_many` ignores the feature and feature state in the supplied context. For per-feature state, use a scan and call `ctx.set_feature_with_state(feature, state)` before each evaluation. Calling `ctx.set_feature(feature)` clears previous state. `evaluate` returns the number of decisions made without individual evaluation.

When an entire source layer shares one context, `evaluate_many` writes a row of filter results per feature. It can reuse rows within a run of MVT features that share a dictionary and have identical inputs to the filters. The return value counts copied rows. For chunked input, reuse a `FilterScan` and call `scan.evaluate_many` with
a buffer of `chunk.len() * plan.filter_count()` booleans. Dictionary bindings
can be reused across chunks. Each call fills its own rows independently.

Use the per-feature API for changing feature state or to avoid storing the whole matrix. The batch method evaluates rows individually for object properties, dynamic keys and filters that need feature IDs or coordinates. It also stops indexing when the first rows have little reuse.

Reuse the plan while the filter list is unchanged and `plan.zoom_range()` contains the filter zoom. The range can cover several zoom levels for `step` filters. Other zoom reads can limit it to one exact value. Outside this range, or without a feature, the plan evaluates each expression individually.

`FilterBatch::compile` returns batches and their ranges in the original filter list. Evaluate any filters outside those ranges individually. `batch.evaluate(zoom, geometry_type, properties)` requires a `GeometryType`. If the feature has no geometry type, use `FilterPlan` or individual evaluation to preserve the null result of `geometry-type`. Passing `GeometryType::Unknown` instead yields the string `"Unknown"`.

For sparse matches, iterate `result.matching_indices()` to visit only matching positions in batch order. Add the compiled range's start for indices in the original filter list. On `None`, evaluate the batch's filters individually.

## Evaluate selected properties

`Layer::prepare_properties` accepts paint keys, layout keys, or a mixture using
`Property::Paint` and `Property::Layout`. It returns `None` if any key is
unavailable. Use `PropertyPlan::new` with borrowed property values to select
outputs from different layers without applying their filters. The plan owns
the selection and shares the compiled expressions. It can be stored alongside
the document or retained after the document is dropped.

```rust
use ml_style_eval::{EvalCtx, Feature, Properties, Value, style::{Document, Paint}};
use serde_json::json;

let doc = Document::parse(json!({"version": 8,
    "sources": {"map": {"type": "vector", "url": "local://tilejson"}},
    "layers":[{"id":"points","type":"circle","source":"map","source-layer":"points","paint":{
    "circle-radius":["number",["get","size"],2], "circle-opacity":0.8
}}]})).unwrap();
let plan = doc.layers()[0].prepare_properties([Paint::CircleRadius, Paint::CircleOpacity]).unwrap();
let mut scan = plan.scan(12.);
let feature = Feature::new(Properties::Object(
    [("size".into(), Value::Number(6.))].into_iter().collect::<ml_style_eval::Object>().into()
));
let ctx = EvalCtx::at_zoom(12.).with_feature(&feature);
let row = scan.evaluate(&ctx);
assert_eq!(row[0].as_f64(), Some(6.));
assert_eq!(row[1].as_f64(), Some(0.8));
```

Output order follows the request, including duplicate keys. Consume the returned
slice before the next call. Keep one scan per worker. It shares identical scalar
program results within a row and caches zoom-only results at the prepared zoom.
For MVT features it can also reuse a result for the same dictionary value of a
single attribute. A table change resets those entries. Other zooms use the
actual context. Supply feature state and image lookups on that context.

## Evaluate a group of layers

Group layers by source and source-layer, then select visible layers for the
display zoom. The plan evaluates shared filters once, visits matches in style
order and applies filter-specific paint simplifications only to those matches.
The callback receives the index in the input group and a temporary row of
values. Skipped layers retain their positions. The plan can outlive the layers,
so a renderer can keep its own array of drawing commands in the same order.

```rust
use ml_style_eval::{EvalCtx, Feature, plan::LayerPlan, style::{Paint, StyleCompiler}};
use serde_json::json;

let input = json!({"layers":[
    {"id":"base","type":"line","filter":["<",["zoom"],12.25],
     "paint":{"line-width":["interpolate",["linear"],["zoom"],12,4,13,8]}},
    {"id":"inner","type":"line","filter":["has","name"],"paint":{"line-width":3}}
]});
let layers = StyleCompiler::new(&input).compile_filtered();
let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
let mut scan = plan.scan(12.5).with_filter_zoom(12.);
let feature = Feature::default();
let ctx = EvalCtx::at_zoom(12.5).with_feature(&feature);
let mut ids = Vec::new();
scan.evaluate(&ctx, |index, row| {
    ids.push(layers[index].layer().id().to_owned());
    assert_eq!(row[0].as_f64(), Some(6.));
});
assert_eq!(ids, ["base"]);

let features = [Feature::default(), Feature::default()];
let mut hits = Vec::new();
scan.evaluate_many(&ctx, &features, |feature, layer, row| {
    hits.push((feature, layer, row[0].as_f64()));
});
assert_eq!(hits, [(0, 0, Some(6.)), (1, 0, Some(6.))]);
```

The base layer passes the filter at tile zoom 12. Its width is 6 at display zoom 12.5. Without `with_filter_zoom(12.)`, the filter would run at 12.5 and exclude the layer. The zoom arguments to `LayerPlan::new` and `plan.scan` prepare filters and properties respectively. By default, both use the actual context zoom at evaluation time.

Every layer must support every requested key. If a key is unavailable,
`LayerPlan::new` and `LayerPlan::from_layers` return a `plan::LayerPlanError`.
Its `layer_index` counts from zero in the supplied group, which may be a subset
of the document. Use `layer_id` and `property` to identify the failing request.

Bulk calls visit features in slice order and matching layers in plan order. The slice replaces the context's feature. Clear any feature state with `ctx.set_feature_state(None)` before calling `evaluate_many`. Debug builds flag leftover state with an assertion, and release builds ignore it. For per-feature state, use `ctx.set_feature_with_state` and `scan.evaluate` in a loop.

For batches of line features, `LayerScan::evaluate_many` can reuse matching layers and paint values across tile dictionaries when the relevant attributes and geometry type agree. Changing the display or filter zoom invalidates these entries. The default budget is 256 KiB per scan, allocated on demand. It covers retained keys, results and the lookup table. Temporary buffers and allocator overhead are extra.

Use `plan.scan(zoom).with_cache_budget(512 * 1024)` for a larger budget or `.with_cache_budget(0)` to disable cross-tile reuse. Reuse within a single batch remains enabled.
An image lookup callback preserves the single-feature evaluation order.

The plan accepts one set of keys common to every selected layer. Build separate groups
for different property selections. Property values are evaluated before any
renderer-specific token substitution.

## Compile successive revisions

Compiled documents and layers are read-only. Use `doc.layers()` to borrow layers in compilation order and `doc.global_state()` to inspect the bound state. Consume the document with `doc.into_parts()` to move resources such as inline GeoJSON into a renderer. The resulting `CompiledLayers` preserves the same order as `StyleCompiler::compile()`. When moving layers into another collection, keep this order if you use `layout_group_index()` or `layout_zoom_group_index()` as indices.

Use `IncrementalCompiler` for edits to a style with the built-in reference.
Supply the complete new JSON on each update. The compiler validates each
revision and rebuilds metadata, layer references, groups and root properties.
It retains successful filter and property expressions from the preceding
revision. Reuse requires matching declaration and syntax, including object
order, and unchanged defaults for the global state keys read by the expression.
Legacy stop functions and invalid expressions are compiled again.

```rust
use ml_style_eval::style::IncrementalCompiler;
use serde_json::json;

let mut compiler = IncrementalCompiler::default();
let mut style = json!({"version":8,"sources":{},"layers":[{
    "id":"bg","type":"background","paint":{
        "background-opacity":["step",["zoom"],0,8,1]
    }
}]});
let (first, diagnostics) = compiler.update(style.clone());
assert!(diagnostics.is_empty());
style["layers"][0]["id"] = json!("renamed");
let (second, _) = compiler.update(style);
assert!(compiler.reused_expressions() > 0);
assert_eq!(first.layers()[0].id(), "bg");
assert_eq!(second.layers()[0].id(), "renamed");
```

Like `Document::parse_with_diagnostics`, an update returns a document even
on validation errors. Check the diagnostics before replacing the displayed
document. Old documents remain usable. Rebuild plans for the new layers.
Use `LayerPlan::from_layers(second.layers(), keys, zoom)` to scan an updated
document directly. For a single load, `Document::parse` avoids retaining
the revision cache.

### Error handling

Expression compilation returns `ParseErrors`. Strict document compilation
returns `Errors<Diagnostic>` on failure. Both support indexing, iteration and
conversion to a vector. They implement `std::error::Error`, as do `ParseError`
and `RuntimeError`, so callers can propagate failures with `?`.

## Evaluate line properties

Use `LineProgram::is_shared(layer)` to check whether one evaluation per zoom suffices for all features. For feature-dependent layers, `LineProgram::build(layer)` combines opacity, width, gap width, offset, blur and color in one program. If construction or evaluation returns `None`, evaluate the properties individually.

If only a subset of the properties can be combined, cache the result of `PartialLinePlan::build(layer)` with the layer. The plan owns its inputs. Create a mutable `plan.scan()` for each tile or worker to keep tag mappings and sampled colors local. For a single scan, `LineProgram::build_partial(layer)` combines both steps.

Call `scan.evaluate(&ctx)` and consume the returned color before the next call. Individual properties receive the full context, including feature state and tile coordinates. `scan.individual_count()` reports how many properties are evaluated separately.

For an MVT source layer, create a separate `program.batch(zoom)` for each scan. Call `batch.evaluate(&ctx)` in feature order. The batch borrows the program and returns the same `Option<LineValues>` as `program.evaluate(&ctx)`. It can reuse results for matching input tags. Switching dictionaries invalidates cached results. A different context zoom bypasses the batch cache. For repeated scans at one paint zoom, `LineProgram::build_at_zoom(layer, zoom)` can specialize steps and numeric interpolation. Its program returns `None` at any other zoom.

## Evaluate a numeric property

For text size, sort keys or other numeric properties, create a local evaluator with `let mut sizes = property.number_evaluator();` and call `sizes.evaluate(&ctx)`. This applies property defaults and returns `Option<f64>`. Keep each evaluator local to one scan so it can reuse results across features with matching inputs.

When many features use the same zoom, `property.number_evaluator_at_zoom(zoom)` also prepares a specialized program for supported composite expressions. Set the actual zoom in the context for each call. For example, a text size evaluator prepared at the layout zoom can also sample the original expression at its interpolation stops. Both programs use worker-local MVT mappings.

## Sample a color ramp

When all stops of a color interpolation are constant, the compiler converts them to Lab, HCL, OKLab or OKLCH once. Each converted stop uses 32 additional bytes. RGB uses the original colors. Ordinary evaluation benefits automatically, including nested expressions.

For a top-level interpolation with fixed colors, `Expression::color_ramp()` also exposes an iterator over samples. Supply the numeric input of the interpolation directly. For example, a ramp driven by `["*", 2, ["zoom"]]` takes a position of 6 at zoom 3. Positions may be unordered. The iterator reuses the current interval and reports errors per sample.

```rust
use ml_style_eval::compile_expression;
use serde_json::json;

let input = json!(["interpolate-lab", ["linear"], ["elevation"], 0, "blue", 800, "red"]);
let expr = compile_expression(&input, &json!({"type":"color"}), None).unwrap();
let ramp = expr.color_ramp().unwrap();
let colors = ramp.samples([0., 400., 800.]).collect::<Result<Vec<_>, _>>().unwrap();
```

## Evaluate map-wide properties

`Document::parse` exposes `light`, `sky`, `terrain` and `projection` as optional sections. A missing section stays `None`. Within a declared section, omitted properties use the reference defaults. Both `get` and `evaluate` accept a JSON name or a key from the corresponding enum (`Light`, `Sky`, `Terrain` or `Projection`).

```rust
use ml_style_eval::style::{Document, Light};
use serde_json::json;

let doc = Document::parse(json!({
    "version": 8, "sources": {}, "layers": [],
    "light": {"intensity": ["interpolate", ["linear"], ["zoom"], 0, 0, 10, 1]}
})).unwrap();
let light = doc.light().unwrap();
assert_eq!(light.evaluate(Light::Intensity, 2.5).unwrap().as_f64(), Some(0.25));
assert_eq!(light.evaluate("anchor", 2.5).unwrap().as_str(), Some("viewport"));
```

Light, sky and projection properties accept zoom expressions, legacy zoom functions and `global-state` expressions bound to the defaults in the document. Terrain takes a raster DEM source name and a constant exaggeration. The evaluator computes target values. It does not animate transitions, transform coordinates or render terrain.

## Reuse compiled expressions

An omitted paint or layout property and an explicit `null` both evaluate to the property's default. Use `layer.paint_properties().declared(key)` or `layer.layout_properties().declared(key)` to distinguish omission (`None`) from explicit `null` (`Some(Declared::Null)`). The `is_set` method returns false for both and true for an explicit value, even when that value equals the default.

`StyleCompiler::new` borrows the style JSON. Compiled layers own their data and can outlive the style. Legacy `ref` layers read inherited fields directly from their immediate parent and keep their own paint declarations.

A single call to `StyleCompiler::compile` shares repeated filters and property expressions across layers. Property declarations must also match, since they control type checks, allowed inputs and fallback values. The temporary lookup table is dropped at the end of compilation. Keep the returned layers to reuse them across features and zoom levels.

For MVT input, `TagTable::from_tags` accepts compact `TagValue` entries and flat key/value index pairs.
`TagTable::new` also accepts a pre-existing `Vec<Value>` and converts it once.
`Properties::get` returns an `Option<PropertyRef<'_>>` for both kinds of storage.
Use `as_str()` or `as_f64()` for a borrowed lookup and `to_value()` when the value must outlive the input.
A missing key returns `None`, while an explicit null returns `Some(PropertyRef::Null)`.

For raw dictionary access, `keys()` and `values()` iterate in dictionary order.
`Properties::tags(table, start..end)` counts individual indices. For raw access, `TagRange::pairs()` preserves repeated keys and unchecked indices. Use `Properties::get` for the last valid value of a key.

```rust
use ml_style_eval::{PropertyRef, TagRange, TagTable, TagValue};

let table = TagTable::from_tags(vec!["road".into()], vec![TagValue::Bool(true)], vec![0, 0]);
let tags = TagRange::new(table.into(), 0..2);
let table = tags.table();
let mut pairs = tags.pairs();
let (key, value) = pairs.next().unwrap();
assert_eq!(table.key(key), Some("road"));
assert!(matches!(table.value(value), Some(PropertyRef::Bool(true))));
```

`PropertyRef::from(text)` borrows a `&str` without allocating. Its `to_value()` copies
the text. For a string from an object or tile dictionary, `to_value()` retains the
existing shared string. The dictionary itself owns its entries.

Both `Properties::Object` and `Properties::Tags` can use the same bytecode evaluator. The compiler keeps the expression tree for unsupported expressions and for inputs that fail runtime checks. No VM-specific setup is required.

For zoom-dependent color interpolation, the VM can select a branch once when the nonconstant stops use the same `match` input and labels with literal colors. At a fixed zoom, `prepare_zoom` can precompute the interpolated color for each branch.

The VM can also select literal arrays and fixed image names. An explicit `image` checks `EvalCtx::image_lookup` on each evaluation, falling back to `EvalCtx::available_images` when no callback is set. Set `ctx.image_lookup = Some(&|name| sprites.contains_key(name))` before calling `property.evaluate(&ctx)` to query a sprite dictionary directly. An implicit conversion from a string leaves the image marked unavailable. Image fallbacks using `coalesce` retain the tree evaluator's handling of unavailable names.

By default, `StyleCompiler` and `Document` bind the values declared in the style's `state` table. The VM can embed these constants. To change state between evaluations, compile layers with `StyleCompiler::with_dynamic_global_state()`. For each key, the context takes precedence over the declared default. An explicit null overrides the default. A key missing from both sources yields null.

```rust
use ml_style_eval::{EvalCtx, GlobalState, style::{Paint, StyleCompiler}};
use serde_json::json;

let style = json!({
    "state": {"width": {"default": 3}},
    "layers": [{"id":"road", "type":"line", "paint":{
        "line-width": ["number", ["global-state", "width"]]
    }}]
});
let layers = StyleCompiler::new(&style).with_dynamic_global_state().compile();
let width = layers[0].paint(Paint::LineWidth);
let overrides = GlobalState::from_values(&json!({"width": 6}))?;
let ctx = EvalCtx::at_zoom(12.);
assert_eq!(width.evaluate(&ctx).as_f64(), Some(3.));
assert_eq!(width.evaluate(&ctx.with_global_state(overrides)).as_f64(), Some(6.));
# Ok::<(), ml_style_eval::ParseErrors>(())
```

Standalone compilers bind a snapshot with `Some(&state)` and read the context at evaluation time with `None`. Choose `GlobalState::from_declarations(&style["state"])` for style defaults or `GlobalState::from_values(&values)` for a flat map. The latter preserves object values, including any field named `default`. Use `layer.is_hidden(&ctx)` to check visibility with the same inputs as the layer properties. Use `FilterPlan` for dynamic filters because `FilterBatch` has no context input.

### Zoom curves and legacy functions

`PropValue::curve()` returns an `analysis::ZoomCurve`. For legacy composite functions, it reports linear interpolation between zoom stops to match how GL JS blends sampled symbol sizes. This applies regardless of how the function selects a value within each zoom table. Use `PropValue::evaluate()` for the property value at a particular zoom. It uses the function's declared `base`.

`convert_function` returns `Result<serde_json::Value, ParseErrors>`. Numeric labels such as `1` and `1.0` refer to the same stop. Conversion merges repeated labels with identical outputs and reports conflicting outputs at the repeated label. Use `Document::parse` to evaluate the original numeric curve when a repeated stop represents a discontinuity.

`compile_expression` and `compile_property_expression` follow MapLibre's legacy conversion rules. They keep the first output for repeated thresholds. For an interval function the first row sets the default and the second row supplies the first threshold. For composite functions, `convert_function` uses linear zoom interpolation for interpolated properties and steps otherwise. As in GL JS, this can change the value when `base` differs from one. `style::migrate` skips composite functions.

For example, suppose a feature has size 1 at zoom 0 and size 10 at zoom 2. With `base: 2`, the two calculations at zoom 1 give different results.

| Calculation | Weight of the upper stop | Size |
|---|---:|---:|
| Linear blending with `curve().interpolation` | 1/2 | 5.5 |
| Direct evaluation with `evaluate()` | 1/3 | 4 |

Lenient loading represents an empty camera function by its constant fallback.

## Validate a style document

Validation checks legacy function stops, output types and property limits. GeoJSON source filters use expression syntax such as `["==", ["get", "class"], "road"]`. Diagnostics include the source ID and expression path. The compiler checks `clusterProperties` only when clustering is enabled. Neither the reducer at index `[0]` nor the mapper at index `[1]` may read `zoom` or `feature-state`. Lenient loading skips invalid filters and retains successfully compiled cluster properties.

Use `Document::parse(style)` to reject styles with validation errors. A successful result accepts warnings. Use `Document::parse_with_diagnostics(style)` to inspect warnings or recover a document with fallback values. Both reuse the compiled layers and root properties.

Call `style::validate(&style)` for diagnostics alone. Use `severity` to decide whether to reject the style and `code` to categorize findings. A path such as `layers[3].paint["line-width"][2]` identifies an argument in the original document, even when an earlier layer failed to compile.

```rust
use ml_style_eval::style::{Document, Severity};
let style = serde_json::json!({"version":8, "sources":{}, "layers":[]});
let (document, diagnostics) = Document::parse_with_diagnostics(style);
assert!(document.layers().is_empty());
assert!(!diagnostics.iter().any(|d| d.severity == Severity::Error));
```

Checks cover required structure, duplicate IDs, layer references, source compatibility, zoom ranges, literal property types and ranges, and errors from the expression compiler. Legacy layer functions and unmet property requirements produce warnings. Paint transitions are checked against the reference for the layer type, including nonnegative `duration` and `delay` values. Validation uses known defaults and skips conditions that depend on runtime values.

For source types outside the bundled reference, the host is responsible for source validation and layer compatibility. These sources are represented as `Source::Unsupported`.

This is a subset of v8 validation. It does not fetch resources, verify external source layers, validate all root options or prove that expression results stay in range. `Document::parse_lenient` skips validation. Invalid filters leave layers unfiltered and invalid property expressions fall back to defaults.

## Diagnose layer expressions

For source references, document structure, property ranges and lint warnings, see [style tools](style-tools.md).

`StyleCompiler::compile_with_diagnostics` returns the compiled layers together with what the compiler had to drop on the way: layers skipped for lack of a `type`, filters and property expressions that do not compile, values that do not convert to the property type, and properties absent from the layer's active property table. Each dropped filter compiles to no filter and each dropped property to its default, so the diagnostics describe exactly the layers you get. `StyleCompiler::layer_diagnostics` returns only the diagnostics. Each finding is a `Diagnostic` with code `Compilation`, a path from the document root such as `layers[0].filter`, and the error message. These are the same entries that `validate` reports for layer compilation.

```rust
use ml_style_eval::style::StyleCompiler;
use serde_json::json;

let style = json!({"version": 8, "layers": [
    {"id": "roads", "type": "line", "paint": {"line-width": ["+", 1, "bad"]}}
]});
let (layers, diagnostics) = StyleCompiler::new(&style).compile_with_diagnostics();
assert_eq!(layers.len(), 1);
assert_eq!(diagnostics[0].path, r#"layers[0].paint["line-width"][2]"#);
```

Properties of layer types missing from the selected property table are not compiled, so they are not reported either. The diagnostics do not validate sources, resource URLs, layer IDs or the document as a whole.

## Optimize a style document

`style::optimize(&mut style)` simplifies supported paint expressions and returns the number of replacements. Serialize the updated `serde_json::Value` to save or distribute the style.

```rust
use ml_style_eval::style::optimize;
use serde_json::json;

let mut style = json!({"version": 8, "layers": [
    {"id": "roads", "type": "line", "source": "roads", "paint": {"line-width": ["+", 2, 3]}}
]});
assert_eq!(optimize(&mut style), 1);
assert_eq!(style["layers"][0]["paint"]["line-width"], json!(["literal", 5.0]));
```

The export pass folds numeric and boolean paint expressions that compile to finite scalar constants. It also combines adjacent arms with identical outputs in paint `match` expressions whose outputs are all scalar literals. The input, label order and fallback are preserved. Invalid expressions, layout and filters are kept as written. Explicit properties such as `icon-offset: [0, 0]` stay in the document even when their value equals the default. When you compile a document in memory, constant expressions already fold during parsing. Compiled properties and filters also share a single copy of scalar global state for that document.

## Compatibility and limits

- The built-in property table covers every layer kind in the [bundled v8 reference](../reference/v8.json), including `fill-extrusion`.
- `Document::parse` rejects validation errors and accepts warnings. `Document::parse_with_diagnostics` returns a document and the findings. `Document::parse_lenient` skips validation. In both fallback modes, an invalid filter can leave a layer unfiltered and an invalid property expression can use its default. Validation covers a subset of v8 and does not fetch resources or inspect tile schemas.
- GeoJSON source filters require expression syntax. For example, use `["==", ["get", "class"], "road"]` instead of the legacy layer filter `["==", "class", "road"]`. A background layer ignores string source references but still checks their types.
- Compiled expressions and filter plans can be shared across threads. Each worker needs its own evaluation context and output buffer. Callers supply feature geometry, tile coordinates and resources when an expression requires them.
- String comparison approximates search collation, with specific rules for German umlauts and Swedish letter order. Results can differ from the full locale data used by `Intl.Collator`.
- For a property that may be absent, use `layer.paint_properties().get(name)`. Calling `layer.paint(name)` with an unknown key panics.
- Internal hash tables use a fixed seed for reproducibility. They do not resist inputs crafted to cause hash collisions.
- Number formatting uses US grouping and decimal separators for all locales.

### Expression nesting

The compiler accepts up to 128 nested JSON arrays or objects per expression, including containers inside `literal`. It checks filters before syntax detection and checks legacy functions before conversion. The resulting expression must also fit the limit, including any `literal` wrapper added by the style compiler. Excessive nesting produces a parse error or a layer diagnostic.

Keep the default recursion limit when deserializing JSON with `serde_json`. For programmatically constructed values, bound the depth at construction time. Processing a style can recurse before the compiler checks its expressions, and dropping a deeply nested value can overflow the stack independently. Stack requirements depend on the expression, target and build profile. Debug builds can require larger stacks even within the nesting limit.

### Expression evaluation limits

The tree evaluator computes a `let` binding on first use and shares the result until that scope ends. Unused bindings are skipped. Each evaluation starts with fresh bindings.

| Limit | Default | Applies to |
| --- | ---: | --- |
| `MAX_BUILT_STRING` | 64 KiB | UTF-8 bytes built by `concat`, `join` (including separators) and `to-string`. Passing an existing string through `to-string` preserves it. |
| `MAX_SPLIT_PARTS` | 65,536 | Parts returned by a single `split`. |
| `MAX_BOUND_BYTES` | 16 MiB | Estimated size of the values held by all active `let` scopes. Arrays use a per-element estimate. |

Exceeding a limit during constant folding produces a compile error. At runtime, `try_evaluate` reports the error and `evaluate` returns the property default. These limits cover the operations above. Total memory use, evaluation time and recursion depth still depend on the input.

## Using no_std with alloc

For `no_std` with `alloc`, disable the default features of both dependencies.

```toml
[dependencies]
ml-style-eval = { version = "0.1", default-features = false }
serde_json = { version = "1", default-features = false, features = ["alloc"] }
```

The application supplies a global allocator. The target must support pointer-width atomics for `Arc`. The optional `archive` feature also works without `std`. The internal test features require `std`.

Without `std`, some floating-point operations use `libm` and may differ in the last bits. Lazy initialization uses spin locks. Avoid calling the evaluator from an interrupt that can preempt initialization.
