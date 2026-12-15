# Evaluating styles

## Evaluate expressions at a fixed zoom

When evaluating many features at one zoom, call `let prepared = expression.prepare_zoom(zoom);` once and reuse `prepared.evaluate(&mut ctx)`. Keep setting `ctx.globals.zoom` to the actual zoom. For supported composite expressions the compiler selects active steps and precomputes numeric interpolation factors. A different zoom uses the original expression. Preparing a program has a cost, so measure setup separately for small batches.

When the zoom changes, call `prepare_zoom` on the same expression again. Supported `step` and numeric `interpolate` expressions compile each visited stop interval once. For interpolation, each handle stores its own factor. Programs stay with the expression and can be reused when returning to a previous interval. Memory use grows with the number of visited intervals. Expressions that also read zoom in their outputs use the existing per-zoom path.

For zoom color curves with compatible `match` or `case` branches, prepared handles share one program that selects a color by feature attributes. Each handle stores the colors interpolated at its own zoom.

Use `Expression::evaluate_without_error_handling` for runtime errors and `Expression::evaluate` for fallback values. Inspect `is_feature_constant`, `is_zoom_constant` and `needs_geometry` when planning evaluation. Other inputs such as feature state and available images can also affect results.

For multiple layers, `Document::prepare_zoom` specializes each shared composite expression once across filters, paint, and layout. Resolve the handles outside the feature loop. For a single expression, `Expression::prepare_zoom` avoids scanning the other layers.

```rust
use ml_style_eval::{EvalCtx, Feature, Object, Properties, Value, style::{Document, Paint}};
use serde_json::json;

let doc = Document::parse(json!({"version": 8, "layers": [{
    "id": "roads", "type": "line",
    "filter": ["==", ["get", "class"], "primary"],
    "paint": {"line-width": ["interpolate", ["linear"], ["zoom"], 10, 1, 14, ["get", "width"]]}
}]}));
let layer = &doc.layers[0];
let prepared = doc.prepare_zoom(12.);
let filter = prepared.expression(layer.filter.as_ref().unwrap());
let width = prepared.property(layer.paint(Paint::LineWidth));
let mut ctx = EvalCtx::default();
ctx.globals.zoom = 12.;
let props = Object::from_iter([("class".into(), Value::str("primary")), ("width".into(), Value::Number(5.))]);
let road = Feature { properties: Properties::Object(props.into()), ..Default::default() };
ctx.feature = Some(&road);
assert!(filter.evaluate(&mut ctx).truthy());
assert_eq!(width.evaluate(&mut ctx).as_f64(), Some(3.));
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
        ctx.feature = Some(feature);
        scan.evaluate(&mut ctx).as_f64().unwrap()
    }).collect()
}
```

## Inspect evaluation inputs

Use `property.evaluate(&mut ctx)` to supply the same feature state, image lookup, and globals as a prepared property. `is_constant()` classifies properties by zoom and feature dependence. A constant property may still read the sprite dictionary. `is_input_independent()` checks whether a property or expression requires any external evaluation input.

`Expression::dependencies()` and `PropValue::dependencies()` return a set of inputs collected at compile time. The set includes all branches and let bindings. It excludes global state bound at compilation, including the state defaults supplied by `StyleCompiler`.

```rust
use ml_style_eval::{Dependencies as D, compile_filter};
use serde_json::json;

let filter = compile_filter(&json!(["==", ["get", "class"], ["global-state", "selected"]]), None).unwrap();
let inputs = filter.dependencies();
assert!(inputs.contains(D::FEATURE_PROPERTIES | D::GLOBAL_STATE));
assert!(!inputs.intersects(D::GEOMETRY | D::FEATURE_ID));
```

`Kind` describes feature and zoom dependence. For example, `line-progress` has `Kind::Constant` and depends on `Dependencies::LINE_PROGRESS`. Check `dependencies().is_empty()` when testing whether evaluation needs external inputs. Spatial predicates require both feature coordinates and a canonical tile ID. The script support flag records a request for host capabilities, which the current evaluator assumes are available.

Symbol layer filters can read `["pitch"]` and `["bearing"]` from `ctx.globals.pitch` and `ctx.globals.bearing` in degrees. Both default to zero. Standalone filters accept both operators. `StyleCompiler` reports an error for other layer types or for paint and layout properties. When caching filter results, include the camera angles indicated by `Dependencies::PITCH` and `Dependencies::BEARING`.

### Find the feature properties a style reads

`Expression::property_keys()` and `PropValue::property_keys()` inspect compiled expressions, filters and legacy functions on demand. `Layer::property_keys()` also includes paint, layout and token substitution in `text-field` and `icon-image`. Use `PropertyKeys::for_layers` to combine selected layers, or query a document by source, source layer and a half-open range of style zooms.

```rust
use ml_style_eval::{PropertyKeys, style::Document};
use serde_json::json;

let doc = Document::parse(json!({"version": 8, "layers": [{
    "id": "places", "type": "symbol", "source": "map", "source-layer": "place",
    "filter": ["==", "class", "city"], "layout": {"text-field": "{name}"}
}]}));
let keys = doc.property_keys("map", Some("place"), 8.0..12.0);
assert_eq!(keys, PropertyKeys::Known(["class".into(), "name".into()].into()));
```

`Known` includes all possible branches and may be empty. A dynamic key, a whole-object `["properties"]` read or an uncompiled layer declaration yields `All`. A key looked up in an explicit object only counts if evaluating the key or object itself reads feature properties. `keys.contains(name)` is always true for `All`.

These queries cover compiled layer evaluation. Before dropping attributes, check `StyleCompiler::compile_with_diagnostics` for skipped layers and retain any inputs needed for source processing such as `promoteId`, GeoJSON filters, clustering and application-specific lookups. Use the entire range of display zooms where the tile may be reused, including overzoom.

### Check when a filter can match

Use `Expression::filter_constraints` with the half-open range of zooms passed to the filter. `Layer::filter_constraints` also intersects the range with the layer's `minzoom` and `maxzoom`. Use the layer method when both zooms are the same.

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
assert!(classes.iter().any(|v| v.strict_eq(&Value::str("primary"))));
assert!(!bounds.property_allows("class", None));
assert!(!bounds.property_allows("class", Some(&Value::str("path"))));
```

The analysis handles direct zoom comparisons, zoom steps, property equality, numeric bounds, presence and array membership, including legacy filters. It combines necessary conditions through `all`, `any`, negation, `case` and `match`. It follows `let` bindings and uses global state bound at compilation. Dynamic keys, collators and unsupported conditions leave the affected input unrestricted. Large sets can widen to unknown. Keep evaluating candidate features because the analysis can lose correlations between properties and zooms.

`property_number_range` gives inclusive numeric bounds. `property_allows` also checks exclusions and distinguishes an absent key (`None`) from a present null (`Some(&Value::Null)`). Use `bounds.may_match(zoom, &feature.properties)` with complete properties to reject impossible candidates before evaluation.

`Document::property_keys` considers display zoom only. To exclude entire layers whose filters cannot pass, use `doc.filtered_property_keys("map", Some("roads"), 8.0..12.0, None)` when the filter uses the display zoom. If the renderer evaluates filters at a separate tile zoom, pass that range as the last argument, for example `Some(14.0..15.0)` for tiles evaluated at zoom 14. Both ranges are half-open. All potential reads of surviving layers are retained.

### Evaluate multiple filters at a known zoom

Use `FilterPlan` when many features share the same set of filters and filter zoom. Select layers for one source layer first. The plan shares ownership of the expressions via `Arc` and can outlive the document. Reuse the plan and the output buffer across features and tiles.

```rust
use ml_style_eval::{EvalCtx, Feature, FilterPlan, Properties, Value, compile_filter};
use serde_json::json;
use std::sync::Arc;

let zoom = 12.0;
let filters = ["primary", "path"].map(|class| {
    Arc::new(compile_filter(&json!(["==", ["get", "class"], class]), None).unwrap())
});
let features = ["path", "primary"].map(|class| {
    let Value::Object(props) = Value::from_json(&json!({"class": class})) else { unreachable!() };
    Feature { properties: Properties::Object(props), ..Default::default() }
});
let plan = FilterPlan::compile(&filters, zoom);
let mut ctx = EvalCtx::default();
ctx.globals.zoom = zoom;

// Allocate a separate scan and output buffer per worker.
let mut scan = plan.scan();
let mut results = vec![false; filters.len()];
for feature in &features {
    ctx.feature = Some(feature);
    scan.evaluate(&mut ctx, &mut results);
    assert_eq!(results.iter().filter(|&&hit| hit).count(), 1);
}

// Or evaluate all features with the same context, one row per feature.
ctx.feature = None;
let mut rows = vec![false; features.len() * filters.len()];
plan.evaluate_many(&ctx, &features, &mut rows);
assert_eq!(rows, [false, true, true, false]);
```

For MVT input, `Expression::scan()`, `PreparedExpression::scan()`, `PreparedProperty::scan()`, and `FilterPlan::scan()` keep dictionary mappings local to the caller. Create one scan per worker and reuse it across features. A change of dictionary rebuilds the mapping. For a single evaluation, call `evaluate` directly. `FilterPlan::evaluate_many` and `LineProgram::batch` already use local mappings.

The plan selects active zoom steps before generating batch code. It also uses necessary conditions to skip impossible filters and, when enough filters require distinct values of a property, tests only the matching group and the common filters. `plan.dispatch_key()` reports that property. Dynamic state, unsupported expressions and failed guards use the original evaluation context. Supply the same globals, feature state and other inputs used for individual evaluation. The return value counts decisions made without individual evaluation.

When an entire source layer shares one context, `evaluate_many` writes a row of filter results per feature. It can reuse rows within a run of MVT features that share a dictionary and have identical inputs to the filters. The return value counts copied rows. No tile data is retained between calls.

Use the per-feature API for changing feature state or to avoid storing the whole matrix. The batch method evaluates rows individually for object properties, dynamic keys and filters that need feature IDs or coordinates. It also stops indexing when the first rows have little reuse.

Reuse the plan while the filter list is unchanged and `plan.zoom_range()` contains the filter zoom. The range can cover several zoom levels for `step` filters. Other zoom reads can limit it to one exact value. Outside this range, or without a feature, the plan evaluates each expression individually. `FilterBatch::compile` remains available for callers that manage their own batches and bit masks across arbitrary zooms. For sparse matches, iterate `result.matching_indices()` to visit only matching positions in batch order. Add the compiled range's start for indices in the original filter list. On `None`, evaluate the batch's filters individually.

## Evaluate selected properties

`Layer::prepare_properties` accepts paint keys, layout keys, or a mixture using
`Property::Paint` and `Property::Layout`. It returns `None` if any key is
unavailable. Use `PropertyPlan::new` with borrowed property values to select
outputs from different layers without applying their filters.

```rust
use ml_style_eval::{EvalCtx, Feature, Properties, Value, style::{Document, Paint}};
use serde_json::json;

let doc = Document::parse(json!({"layers":[{"type":"circle","paint":{
    "circle-radius":["number",["get","size"],2], "circle-opacity":0.8
}}]}));
let plan = doc.layers[0].prepare_properties([Paint::CircleRadius, Paint::CircleOpacity]).unwrap();
let mut scan = plan.scan(12.);
let feature = Feature::new(Properties::Object(
    [("size".into(), Value::Number(6.))].into_iter().collect::<ml_style_eval::Object>().into()
));
let mut ctx = EvalCtx::new(&feature);
ctx.globals.zoom = 12.;
let row = scan.evaluate(&mut ctx);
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
The callback receives a temporary row of values.

```rust
use ml_style_eval::{EvalCtx, Feature, style::{LayerPlan, Paint, StyleCompiler}};
use serde_json::json;

let input = json!({"layers":[
    {"id":"base","type":"line","paint":{"line-width":6}},
    {"id":"inner","type":"line","filter":["has","name"],"paint":{"line-width":3}}
]});
let layers = StyleCompiler::new(&input).compile_filtered();
let plan = LayerPlan::new(&layers, [Paint::LineWidth], 12.).unwrap();
let mut scan = plan.scan(12.5);
let feature = Feature::default();
let mut ctx = EvalCtx::new(&feature);
ctx.globals.zoom = 12.5;
let mut ids = Vec::new();
scan.evaluate_at_filter_zoom(&mut ctx, 12., |layer, row| {
    ids.push(layer.id.clone());
    assert_eq!(row[0].as_f64(), Some(6.));
});
assert_eq!(ids, ["base"]);
```

Use `scan.evaluate` when filters and properties use the same zoom. The plan
accepts one set of keys common to every selected layer. Build separate groups
for different property selections. Property values are evaluated before any
renderer-specific token substitution.

## Compile successive revisions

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
assert_eq!(first.layers[0].id, "bg");
assert_eq!(second.layers[0].id, "renamed");
```

Like `Document::parse_with_diagnostics`, an update returns a document even
on validation errors. Check the diagnostics before replacing the displayed
document. Old documents remain usable. Rebuild plans for the new layers.
Use `LayerPlan::from_layers(&second.layers, keys, zoom)` to scan an updated
document directly. For a single load, `Document::try_parse` avoids retaining
the revision cache.

### Error handling

Expression compilation returns `ParseErrors`. Strict document compilation
returns `Errors<Diagnostic>` on failure. Both support indexing, iteration and
conversion to a vector. They implement `std::error::Error`, as do `ParseError`
and `RuntimeError`, so callers can propagate failures with `?`.

## Evaluate line properties

Use `LineProgram::is_shared(layer)` to check whether one evaluation per zoom suffices for all features. For feature-dependent layers, `LineProgram::build(layer)` combines opacity, width, gap width, offset, blur and color in one program. If construction or evaluation returns `None`, evaluate the properties individually.

If only a subset of the properties can be combined, cache the result of `PartialLinePlan::build(layer)` with the layer. The plan owns its inputs. Create a mutable `plan.scan()` for each tile or worker to keep tag mappings and sampled colors local. For a single scan, `LineProgram::build_partial(layer)` combines both steps.

Call `scan.eval(feature, zoom, &document.global_state)` and consume the returned color before the next call. Use `scan.eval_with_tile(feature, zoom, Some(tile_id), &document.global_state)` for properties that need tile coordinates, such as expressions using `within` or `distance`. `scan.individual_count()` reports how many properties are evaluated separately.

For an MVT source layer, create a separate `program.batch(zoom)` for each scan. Call `batch.eval(feature)` in feature order. The batch borrows the program and returns the same `Option<LineValues>` as `program.eval(feature, zoom)`. It can reuse results for matching input tags. Switching dictionaries invalidates cached results. For repeated scans at one paint zoom, `LineProgram::build_at_zoom(layer, zoom)` can specialize steps and numeric interpolation. Its program returns `None` at any other zoom.

## Evaluate a numeric property

For text size, sort keys or other numeric properties, create a local evaluator with `let mut sizes = property.number_evaluator();` and call `sizes.eval(zoom, feature, canonical, &document.global_state)`. This applies property defaults and returns `Option<f64>`. Keep each evaluator local to one scan so it can reuse results across features with matching inputs.

When many features use the same zoom, `property.number_evaluator_at_zoom(zoom)` also prepares a specialized program for supported composite expressions. Pass the actual zoom to each `eval` call. For example, a text size evaluator prepared at the layout zoom can also sample the original expression at its interpolation stops. Both programs use worker-local MVT mappings.

## Sample a color ramp

When all stops of a color interpolation are constant, the compiler converts them to Lab, HCL, OKLab or OKLCH once. Each converted stop uses 32 additional bytes. RGB uses the original colors. Ordinary evaluation benefits automatically, including nested expressions.

For a top-level interpolation with fixed colors, `Expression::color_ramp()` also exposes an iterator over samples. Supply the numeric input of the interpolation directly. For example, a ramp driven by `["*", 2, ["zoom"]]` takes a position of 6 at zoom 3. Positions may be unordered. The iterator reuses the current interval and reports errors per sample.

```rust
use ml_style_eval::create_expression;
use serde_json::json;

let input = json!(["interpolate-lab", ["linear"], ["elevation"], 0, "blue", 800, "red"]);
let expr = create_expression(&input, &json!({"type":"color"}), None).unwrap();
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
}));
let light = doc.light.as_ref().unwrap();
assert_eq!(light.evaluate(Light::Intensity, 2.5).unwrap().as_f64(), Some(0.25));
assert_eq!(light.evaluate("anchor", 2.5).unwrap().as_str(), Some("viewport"));
```

Light, sky and projection properties accept zoom expressions. Terrain takes a raster DEM source name and a constant exaggeration. The evaluator computes target values. It does not animate transitions, transform coordinates or render terrain.

## Reuse compiled expressions

An omitted paint or layout property and an explicit `null` both evaluate to the property's default. Use `layer.paint.declared(key)` or `layer.layout.declared(key)` to distinguish omission (`None`) from explicit `null` (`Some(Declared::Null)`). The `is_set` method returns false for both and true for an explicit value, even when that value equals the default.

`StyleCompiler::new` borrows the style JSON. `StyleCompiler::with_spec` also borrows the custom property reference. Keep those inputs alive while using the compiler. The compiled layers own their data and can outlive both inputs. Legacy `ref` layers read inherited fields directly from their immediate parent and keep their own paint declarations.

A single call to `StyleCompiler::compile` shares repeated filters and property expressions across layers. Property declarations must also match, since they control type checks, allowed inputs and fallback values. The temporary lookup table is dropped at the end of compilation. Keep the returned layers to reuse them across features and zoom levels.

Both `Properties::Object` and `Properties::Tags` can use the same bytecode evaluator. The compiler keeps the expression tree for unsupported expressions and for inputs that fail runtime checks. No VM-specific setup is required.

For zoom-dependent color interpolation, the VM can select a branch once when the nonconstant stops use the same `match` input and labels with literal colors. At a fixed zoom, `prepare_zoom` can precompute the interpolated color for each branch.

The VM can also select literal arrays and fixed image names. An explicit `image` checks `EvalCtx::image_lookup` on each evaluation, falling back to `EvalCtx::available_images` when no callback is set. Use `Some(&|name| sprites.contains_key(name))` with `PropValue::eval_with_images` to query a sprite dictionary directly. An implicit conversion from a string leaves the image marked unavailable. Image fallbacks using `coalesce` retain the tree evaluator's handling of unavailable names.

For `global-state`, `StyleCompiler` binds the defaults in the style's `state` table. The standalone expression and filter functions accept a flat object of values. With `Some(&state)`, the VM specializes reads to those values, including comparisons with feature properties. With `None`, it reads `ctx.globals.global_state` on each evaluation. A missing key yields null. Filter batches take no context, so filters that require runtime state are evaluated individually.

## Validate a style document

Use `Document::try_parse(style)` to reject styles with validation errors. A successful result accepts warnings. Use `Document::parse_with_diagnostics(style)` to inspect warnings or recover a document with fallback values. Both reuse the compiled layers and root properties.

Call `style::validate(&style)` for diagnostics alone. Use `severity` to decide whether to reject the style and `code` to categorize findings. A path such as `layers[3].paint["line-width"][2]` identifies an argument in the original document, even when an earlier layer failed to compile.

```rust
use ml_style_eval::style::{Document, Severity};
let style = serde_json::json!({"version":8, "sources":{}, "layers":[]});
let (document, diagnostics) = Document::parse_with_diagnostics(style);
assert!(document.layers.is_empty());
assert!(!diagnostics.iter().any(|d| d.severity == Severity::Error));
```

Checks cover required structure, duplicate IDs, layer references, source compatibility, zoom ranges, literal property types and ranges, and errors from the expression compiler. Legacy functions and unmet property requirements produce warnings. Validation uses known defaults and skips conditions that depend on runtime values.

This is a subset of v8 validation. It does not fetch resources, verify external source layers, validate all root options or prove that expression results stay in range. `Document::parse` remains permissive and skips validation.

## Diagnose layer expressions

For source references, document structure, property ranges and lint warnings, see [style tools](style-tools.md).

`StyleCompiler::compile_with_diagnostics` returns the compiled layers together with what the compiler had to drop on the way: layers skipped for lack of a `type`, filters and property expressions that do not compile, values that do not convert to the property type, and properties absent from the layer's active property table. Each dropped filter compiles to no filter and each dropped property to its default, so the diagnostics describe exactly the layers you get. `StyleCompiler::layer_diagnostics` returns only the diagnostics. Each diagnostic gives the layer index, ID when available, location within the layer, and error message.

```rust
use ml_style_eval::style::StyleCompiler;
use serde_json::json;

let style = json!({"version": 8, "layers": [
    {"id": "roads", "type": "line", "paint": {"line-width": ["+", 1, "bad"]}}
]});
let (layers, diagnostics) = StyleCompiler::new(&style).compile_with_diagnostics();
assert_eq!(layers.len(), 1);
assert_eq!(diagnostics[0].layer_id.as_deref(), Some("roads"));
assert_eq!(diagnostics[0].path, r#"paint["line-width"][2]"#);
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

- The built-in property table covers every layer kind in the [bundled v8 reference](../reference/v8.json), including `fill-extrusion`. `StyleCompiler::with_spec` accepts other layout and paint tables within the supported expression and type system.
- Document compilation is permissive. Unknown properties are skipped, invalid filters can become absent, and invalid property expressions can fall back to defaults. Use the individual compilation functions for diagnostics. A compiled document cannot round-trip the input or certify a style as valid.
- Compiled expressions and filter plans can be shared across threads. Each worker needs its own evaluation context and output buffer. Callers supply feature geometry, tile coordinates and resources when an expression requires them.
- String comparison approximates search collation, with specific rules for German umlauts and Swedish letter order. Results can differ from the full locale data used by `Intl.Collator`.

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

Exceeding a limit during constant folding produces a compile error. At runtime, `evaluate_without_error_handling` reports the error and `evaluate` returns the property default. These limits cover the operations above. Total memory use, evaluation time and recursion depth still depend on the input.
