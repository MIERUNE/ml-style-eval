# MapLibre compatibility

The [Style Specification v8](../reference/v8.json) defines property types and expression semantics. For cases it leaves open, we use the [Style Spec implementation and fixtures](https://github.com/maplibre/maplibre-style-spec/tree/979879f16c894270eb26bf913ab5711914dc28a1). We check rendering conventions against MapLibre GL JS 6.15.0. Native SDK behavior can differ and is outside the 0.1 compatibility target.

## Legacy composite functions

Consider a symbol size that goes from 1 at zoom 0 to 10 at zoom 2 for the same feature, with an exponential base of 2. At zoom 1, the result depends on the operation.

| Operation | Result | Reason |
| --- | --- | --- |
| Load with `Document::parse` and call `PropValue::evaluate` | 4.0 | Direct evaluation uses the declared base, giving the upper stop a weight of 1/3. |
| Read `PropValue::curve` and blend endpoint sizes | 5.5 | GL JS uses a linear weight of 1/2 for symbol sizing. |
| Call `compile_property_expression` and evaluate the result | 5.5 | Conversion uses linear zoom interpolation for interpolatable properties. |

These distinctions follow `createFunction` and `convertFunction` in `@maplibre/maplibre-gl-style-spec` 26.4.4. Use direct evaluation to preserve the original function. The [usage guide](usage.md#zoom-curves-and-legacy-functions) describes migration behavior.

## Line gradients

`Expression::is_step()` checks the outermost node, matching GL JS line gradient sampling. A `step` wrapped in `let` or `coalesce` returns false. Use `zoom_stops()` to inspect the zoom thresholds of a compiled property expression.

See [validation and evaluation limits](usage.md#compatibility-and-limits) and [compatibility tests](development.md#compatibility-cases).
