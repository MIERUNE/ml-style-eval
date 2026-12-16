# MapLibre compatibility

The [Style Specification v8](../reference/v8.json) defines property types and expression semantics. For cases it leaves open, we use the [Style Spec implementation and fixtures](https://github.com/maplibre/maplibre-style-spec/tree/979879f16c894270eb26bf913ab5711914dc28a1). We check rendering conventions against MapLibre GL JS 6.15.0. Native SDK behavior can differ and is outside the 0.1 compatibility target.

## GeoJSON source filters

Use expression syntax to read a feature property in a GeoJSON source filter.
For example, write `["==", ["get", "a"], 1]`. The legacy layer filter
`["==", "a", 1]` passes validation in Style Spec 26.4.4, but compiling it as
a source expression fails because it compares a string with a number.

`Document::parse` reports this compilation error and rejects the document.
`Document::parse_with_diagnostics` returns the error alongside a document
that omits the invalid filter. This can admit additional features.
Use strict parsing when the filter must be applied.

## Legacy composite functions

Consider a symbol size that goes from 1 at zoom 0 to 10 at zoom 2 for the same feature, with an exponential base of 2. At zoom 1, the result depends on the operation.

| Operation | Result | Reason |
| --- | --- | --- |
| Load with `Document::parse` and call `PropValue::evaluate` | 4.0 | Direct evaluation uses the declared base, giving the upper stop a weight of 1/3. |
| Read `PropValue::curve` and blend endpoint sizes | 5.5 | GL JS uses a linear weight of 1/2 for symbol sizing. |
| Call `compile_property_expression` and evaluate the result | 5.5 | Conversion uses linear zoom interpolation for interpolatable properties. |

These distinctions follow `createFunction` and `convertFunction` in `@maplibre/maplibre-gl-style-spec` 26.4.4. Use direct evaluation to preserve the original function. The [usage guide](usage.md#zoom-curves-and-legacy-functions) describes migration behavior.

## Duplicate stops in legacy functions

For `line-width: {"stops":[[1,2],[1,4],[5,8]]}` at zoom 2, `Document::parse` followed by `PropValue::evaluate` returns 5.0. The curve rises from 4 to 8 after zoom 1. As in MapLibre, `compile_property_expression` keeps the first output at zoom 1 and interpolates from 2 to 8, yielding 3.5. The explicit `convert_function` API reports the conflict at `stops[1][0]`, and `style::migrate` leaves the function unchanged.

## Line gradients

`Expression::is_step()` checks the outermost node, matching GL JS line gradient sampling. A `step` wrapped in `let` or `coalesce` returns false. Use `zoom_stops()` to inspect the zoom thresholds of a compiled property expression.

See [validation and evaluation limits](usage.md#compatibility-and-limits) and [compatibility tests](development.md#compatibility-cases).
