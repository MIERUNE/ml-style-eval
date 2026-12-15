# ml-style-eval

A Rust library for compiling and evaluating [MapLibre Style Spec](https://maplibre.org/maplibre-style-spec/) expressions, filters, and layer properties.

It also validates, analyzes, and optimizes style JSON.

Requires Rust 1.100 or later. Runs on native targets and WebAssembly.

## Installation

```sh
cargo add ml-style-eval serde_json
```

## Example

```rust
use ml_style_eval::{EvalCtx, Feature, Object, Properties, Value, compile_filter};
use serde_json::json;

let filter = compile_filter(&json!(["==", ["get", "class"], "primary"]), None).unwrap();

let matches = |class: &str| {
    let props = Object::from_iter([("class".into(), Value::str(class))]);
    let feature = Feature::new(Properties::Object(props.into()));
    let ctx = EvalCtx::new(&feature);
    filter.evaluate(&ctx).truthy()
};

assert!(matches("primary"));
assert!(!matches("path"));
```

On runtime errors, `evaluate` returns a fallback value. `try_evaluate` returns the error and its location.

## API

| Function | Description |
| --- | --- |
| `compile_filter` | Compile a modern or legacy filter. |
| `compile_filter_expression` | Compile a filter using expression syntax only. |
| `compile_expression` | Compile an expression and check its result type. |
| `compile_property_expression` | Compile an expression with the property’s type and restrictions on zoom and feature data. |
| `style::StyleCompiler::new` | Prepare a compiler for layers, references, defaults, and global state. |
| [`style::validate`](docs/usage.md#validate-a-style-document) | Check a style before compilation and report errors and warnings with codes and document paths. |
| `style::Document::parse` | Compile layers and map-wide properties, and read sources and asset references. |

`Document::parse` returns a `Result` and rejects styles with validation errors. Warnings alone are accepted. Use `Document::parse_with_diagnostics` to keep the document and inspect all findings.

With `Document::parse_lenient` or `Document::parse_with_diagnostics`, a filter that fails to compile leaves the layer unfiltered. Invalid property expressions fall back to their defaults. [`StyleCompiler::compile_with_diagnostics`](docs/usage.md#diagnose-layer-expressions) reports both cases.

This crate enables `serde_json`’s `preserve_order` and `float_roundtrip` features.
Other dependencies using the same `serde_json` build share those settings.

Use [`plan`](docs/usage.md#choose-a-plan) to evaluate groups of filters, properties or layers.
The `analysis` module exposes expression metadata, input dependencies and filter constraints.

### API stability

The 0.1 series is experimental. Use the plans in `ml_style_eval::plan` for new
batch evaluation code. The specialized line, numeric and filter APIs
(`LineProgram`, `PartialLinePlan`, `NumberEvaluator` and `FilterBatch`) and
the `Prepared*` types may change in a future minor release.

## Performance

The compiler folds constant expressions and shares repeated filters across layers. A virtual machine (VM) runs portable bytecode for supported expressions. The tree evaluator handles unsupported operations and inputs that fail runtime checks.

| Workload | API |
| --- | --- |
| Many features at one zoom | [`prepare_zoom`](docs/usage.md#evaluate-expressions-at-a-fixed-zoom) precomputes step selection and interpolation factors for supported expressions. |
| Multiple filters at one zoom | [`FilterPlan`](docs/usage.md#evaluate-multiple-filters-at-a-known-zoom) evaluates filters together across features. |
| Selected paint and layout properties | [`PropertyPlan`](docs/usage.md#evaluate-selected-properties) evaluates a row of requested outputs. |
| Filtered layers from one source layer | [`LayerPlan`](docs/usage.md#evaluate-a-group-of-layers) shares filters and property results. |
| Successive style edits | [`IncrementalCompiler`](docs/usage.md#compile-successive-revisions) reuses unchanged expressions. |
| Line paint properties | [`LineProgram`](docs/usage.md#evaluate-line-properties) evaluates opacity, width, gap width, offset, blur, and color together. |
| One numeric property across a tile | [`number_evaluator`](docs/usage.md#evaluate-a-numeric-property) reuses results for matching inputs. |

## Compatibility and limits

The compatibility baseline is MapLibre Style Spec v8. The [bundled reference](reference/v8.json) and expression fixtures come from [Style Spec commit 979879f](https://github.com/maplibre/maplibre-style-spec/tree/979879f16c894270eb26bf913ab5711914dc28a1). Filter syntax tests use `@maplibre/maplibre-gl-style-spec` 26.4.4 and cases from [MapLibre GL JS commit 99db4c8](https://github.com/maplibre/maplibre-gl-js/tree/99db4c8b80c0c2edd160fb753468cc6c2d7987a8). See [compatibility cases](docs/development.md#compatibility-cases) for how to reproduce the checks.

Where v8 leaves behavior unspecified, we follow the Style Spec implementation and its tests. For rendering conventions such as symbol sizing and line gradients, we follow MapLibre GL JS 6.15.0. MapLibre Native may differ. See [compatibility](docs/compatibility.md) for examples.

Use `Document::parse` for checked loading. Invalid input detected by the validator or expression compiler produces diagnostics. Validation covers a subset of the specification. The crate does not guarantee panic-free execution for every input. For example, use `layer.paint_properties().get(name)` when a property may be absent, since `layer.paint(name)` panics on an unknown key.

- Expressions accept up to 128 nested JSON containers. Generated strings are limited to 64 KiB for `concat`, `join` and `to-string`. A single `split` can return up to 65,536 parts. Active `let` bindings have a combined estimated size limit of 16 MiB. See [evaluation limits](docs/usage.md#expression-evaluation-limits) for details.
- Legacy composite functions report linear zoom blending for symbol rendering. Direct evaluation honors the exponential base. See [zoom curves](docs/usage.md#zoom-curves-and-legacy-functions).
- String comparison approximates search collation. Number formatting uses US grouping and decimal separators for all locales.
- Compiled expressions and layers implement `Send + Sync`. Each worker owns its evaluation context.
- The `internal-testing` and `internal-verify-vm` features and their APIs are outside the crate’s SemVer guarantees.

## Documentation

- [Usage and batch evaluation](docs/usage.md)
- [Style validation, linting, analysis and the CLI](docs/style-tools.md)
- [Benchmarks](docs/benchmarks.md)
- [Development and testing](docs/development.md)

## License and origins

This project is inspired by [ml2drender](https://github.com/Kanahiro/ml2drender).

See [LICENSE](LICENSE) for the BSD-3-Clause terms and third-party notices.
