//! Offline checks for document structure and the declarations used by this evaluator.
mod document;
mod legacy;
mod literals;

// Legacy functions permit equal adjacent inputs. Expression stops are stricter.
pub(super) fn descending_stop(previous: Option<f64>, current: f64) -> bool {
    previous.is_some_and(|prev| current < prev)
}

use super::{CompiledStyle, Layer, LayerType, StyleCompiler, inherited};
use crate::{Node, Value};
pub(super) use literals::spec as property_spec;
use serde_json::Value as J;
use std::{collections::BTreeSet, sync::LazyLock};

static RULES: LazyLock<J> =
    LazyLock::new(|| serde_json::from_slice(include_bytes!("rules.json")).expect("generated rules"));

fn known_source(kind: &str) -> bool {
    matches!(kind, "vector" | "raster" | "raster-dem" | "geojson" | "image" | "video")
}

pub(super) fn paint_transition(ty: &str, name: &str) -> bool {
    name.strip_suffix("-transition").is_some_and(|base| RULES[format!("paint_{ty}")][base]["transition"] == true)
}

fn violated_limit(rule: &J, n: f64) -> Option<(&'static str, f64)> {
    if let Some(min) = rule["minimum"].as_f64().filter(|min| n < *min) {
        return Some(("minimum", min));
    }
    rule["maximum"].as_f64().filter(|max| n > *max).map(|max| ("maximum", max))
}

pub(super) fn paint_literal_in_range(ty: &str, name: &str, value: &J) -> bool {
    value[0] != "literal"
        || value[1].as_f64().is_none_or(|n| violated_limit(&RULES[format!("paint_{ty}")][name], n).is_none())
}

/// Errors identify invalid input. Warnings identify compatibility or usage issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    /// Prevents strict document parsing.
    Error,
    /// Advisory finding that permits strict parsing.
    Warning,
}

/// Match on this category instead of parsing diagnostic messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticCode {
    /// Malformed style structure.
    Structure,
    /// Unsupported style version.
    Version,
    /// Repeated layer ID.
    DuplicateLayer,
    /// Invalid layer reference.
    InvalidReference,
    /// Missing source declaration.
    UnknownSource,
    /// Incompatible source type.
    SourceType,
    /// Unsupported style construct.
    Unsupported,
    /// Invalid zoom bounds.
    ZoomRange,
    /// Incorrect property type.
    PropertyType,
    /// Property value outside its allowed range.
    PropertyRange,
    /// Unmet property prerequisite.
    Requires,
    /// Expression compilation failed.
    Compilation,
    /// Legacy function syntax.
    LegacyFunction,
    /// Declaration preserved because migration could change its meaning.
    MigrationSkipped,
    /// Source unused by layers.
    UnusedSource,
    /// Filter that cannot match.
    ImpossibleFilter,
    /// Filter with a redundant condition.
    RedundantFilter,
}

/// One finding in the original style JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// Effect on strict parsing.
    pub severity: Severity,
    /// Machine-readable category.
    pub code: DiagnosticCode,
    /// Location from the document root, including any expression argument index.
    pub path: String,
    /// Description of the finding.
    pub message: String,
}

/// Check document structure, source references, layer declarations and compilation.
///
/// This covers a subset of v8. Legacy functions, unmet property requirements
/// and unsupported features may produce warnings. The check does not fetch
/// resources, inspect tile schemas or evaluate dynamic expressions on features.
///
/// ```
/// use ml_style_eval::style::{validate, DiagnosticCode, Severity};
/// let style = serde_json::json!({"version":8,"sources":{},"layers":[
///     {"id":"roads","type":"line","source":"missing"}
/// ]});
/// let issues = validate(&style);
/// assert_eq!(issues[0].severity, Severity::Error);
/// assert_eq!(issues[0].code, DiagnosticCode::UnknownSource);
/// assert_eq!(issues[0].path, "layers[0].source");
/// ```
pub fn validate(style: &J) -> Vec<Diagnostic> {
    check(style, false).1
}

/// Run validation and add warnings about unused sources
/// and constant or impossible filters. Checks filter feasibility across all zooms.
pub fn lint(style: &J) -> Vec<Diagnostic> {
    check(style, true).1
}

use DiagnosticCode::*;

#[derive(Default)]
struct Report(Vec<Diagnostic>);
impl Report {
    fn error(&mut self, code: DiagnosticCode, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Diagnostic { severity: Severity::Error, code, path: path.into(), message: message.into() });
    }
    fn warn(&mut self, code: DiagnosticCode, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Diagnostic { severity: Severity::Warning, code, path: path.into(), message: message.into() });
    }

    fn source(&mut self, id: &str, source: &J) {
        let path = format!("sources[{id:?}]");
        let Some(ty) = source["type"].as_str() else {
            self.error(SourceType, format!("{path}.type"), "Expected a source type.");
            return;
        };
        // Host-defined sources have their own schema and layer compatibility rules.
        if !known_source(ty) {
            return;
        }
        document::fields(self, source, &format!("source_{}", ty.replace('-', "_")), &path);
        if matches!(ty, "vector" | "raster" | "raster-dem" | "geojson") {
            let [min, max] = ["minzoom", "maxzoom"].map(|field| {
                let value = source.get(field)?;
                if !value.is_number() {
                    self.error(ZoomRange, format!("{path}.{field}"), "Expected a numeric zoom.");
                    return None;
                }
                document::number(self, value, || format!("{path}.{field}"))
            });
            if let (Some(min), Some(max)) = (min, max)
                && min > max
            {
                self.error(ZoomRange, format!("{path}.maxzoom"), "Source maxzoom must be at least minzoom.");
            }
        }
        let urls = |v: &J| v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(J::is_string));
        match ty {
            "vector" | "raster" | "raster-dem" => {
                if source.get("url").is_some_and(|v| !v.is_string()) {
                    self.error(Structure, format!("{path}.url"), "Expected a TileJSON URL.");
                }
                if source.get("tiles").is_some_and(|v| !urls(v)) {
                    self.error(Structure, format!("{path}.tiles"), "Expected a nonempty array of tile URLs.");
                }
                if source.get("url").is_none() && source.get("tiles").is_none() {
                    self.error(Structure, path, "Expected a TileJSON URL or a nonempty tiles array.");
                }
            }
            "geojson" => {
                if !source["data"].is_object() && !source["data"].is_string() {
                    self.error(Structure, format!("{path}.data"), "Expected a GeoJSON object or URL.");
                }
            }
            "image" | "video" => {
                if ty == "video" {
                    self.warn(Unsupported, format!("{path}.type"), "The evaluator does not support video sources.");
                }
                if ty == "image" && !source["url"].is_string() {
                    self.error(Structure, format!("{path}.url"), "Expected an image URL.");
                }
                if ty == "video" && !urls(&source["urls"]) {
                    self.error(Structure, format!("{path}.urls"), "Expected video URLs.");
                }
                let Some(corners) = source["coordinates"].as_array().filter(|a| a.len() == 4) else {
                    self.error(Structure, format!("{path}.coordinates"), "Expected four coordinate pairs.");
                    return;
                };
                for (i, corner) in corners.iter().enumerate() {
                    let Some(pair) = corner.as_array().filter(|p| p.len() == 2) else {
                        self.error(Structure, format!("{path}.coordinates"), "Expected four coordinate pairs.");
                        return;
                    };
                    for (j, value) in pair.iter().enumerate() {
                        document::number(self, value, || format!("{path}.coordinates[{i}][{j}]"));
                    }
                }
            }
            _ => {}
        }
    }

    fn properties(&mut self, section: &str, props: &J, context: &DeclarationContext<'_>) {
        let Some(map) = props.as_object() else {
            self.error(Structure, format!("{}.{}", context.path, section), "Expected a property object.");
            return;
        };
        let rules = &RULES[format!("{section}_{}", context.ty)];
        for (key, v) in map {
            if section == "paint" && paint_transition(context.ty, key) {
                let path = format!("{}.paint[{key:?}]", context.path);
                super::root::check_transition(v, &path, &mut |code, path, message| self.error(code, path, message));
                continue;
            }
            if v.is_null() {
                continue;
            }
            let path = || format!("{}.{section}[{key:?}]", context.path);
            if let Some(spec) = literals::spec(context.ty, section, key) {
                if v.is_object() {
                    legacy::check(self, spec, &rules[key], v, &path());
                } else if !crate::is_expression(v) {
                    literals::check_value(self, spec, v, &path());
                }
            }
            if v.is_object() && (v.get("stops").is_some() || v["type"] == "identity") {
                self.warn(LegacyFunction, path(), "Consider replacing this legacy function with an expression.");
            }
            let Some(rule) = rules.get(key) else { continue };
            let wrapped = v.get(0).is_some_and(|op| op == "literal");
            let literal = if wrapped { &v[1] } else { v };
            literals::check_range(self, rule, literal, || if wrapped { format!("{}[1]", path()) } else { path() });
            for req in rule["requires"].as_array().into_iter().flatten() {
                if let Some(reason) = context.unmet(req) {
                    self.warn(Requires, path(), reason);
                }
            }
        }
    }
}

struct DeclarationContext<'a> {
    path: &'a str,
    ty: &'a str,
    source: &'a J,
    layout: &'a J,
    paint: &'a J,
}
impl DeclarationContext<'_> {
    fn unmet(&self, req: &J) -> Option<String> {
        let prop = |name: &str| self.layout.get(name).or_else(|| self.paint.get(name)).filter(|v| !v.is_null());
        if let Some(key) = req.as_str() {
            return prop(key).is_none().then(|| format!("Requires {key:?}."));
        }
        if let Some(key) = req["!"].as_str() {
            return prop(key).is_some().then(|| format!("Conflicts with {key:?}."));
        }
        if let Some(ty) = req["source"].as_str() {
            let fields = req["has"].as_object()?;
            return (self.source["type"] != ty || fields.iter().any(|(key, v)| self.source[key] != *v))
                .then(|| format!("Requires a {ty} source with {}.", req["has"]));
        }
        let (key, expected) = req.as_object()?.iter().next()?;
        let actual = prop(key).or_else(|| {
            literals::spec(self.ty, "layout", key).or_else(|| literals::spec(self.ty, "paint", key))?.default_json()
        })?;
        if actual.is_array() || actual.is_object() || actual == "auto" {
            return None;
        }
        let ok = expected.as_array().map_or(actual == expected, |values| values.contains(actual));
        (!ok).then(|| format!("Requires {key:?} to match {expected}."))
    }
}

pub(super) fn check(style: &J, lint: bool) -> (CompiledStyle, Vec<Diagnostic>) {
    check_with_cache(style, lint, None)
}

pub(super) fn check_with_cache<'a>(
    style: &'a J,
    lint: bool,
    reuse: Option<super::incremental::Reuse<'a>>,
) -> (CompiledStyle, Vec<Diagnostic>) {
    let mut out = Report::default();
    let compiler = StyleCompiler::new(style);
    let mut unused = check_sources(style, lint, &mut out);
    let sections = super::root::sections(style, &compiler.global_state().0, &mut |code, path, message| {
        out.error(code, path, message)
    });
    let (layers, issues) = compiler.compile_cached(reuse);
    let geojson = super::geojson_options(style, &compiler.global_state().0, |id, field, message| {
        out.error(Compilation, format!("sources[{id:?}].{field}"), message);
    });
    let compiled = CompiledStyle { geojson, sections, layers, global_state: compiler.global_state().clone() };
    if let Some(id) = style["terrain"]["source"].as_str() {
        unused.remove(id);
        if style["sources"].get(id).is_none() {
            out.error(UnknownSource, "terrain.source", format!("Unknown source {id:?}."));
        } else if style["sources"][id]["type"].as_str().is_some_and(|t| known_source(t) && t != "raster-dem") {
            out.error(SourceType, "terrain.source", "Expected a raster-dem source.");
        }
    }
    let Some(layers) = style["layers"].as_array() else {
        if style.is_object() {
            out.error(Structure, "layers", "Expected an array of layers.");
        }
        return (compiled, out.0);
    };
    let mut ids = BTreeSet::new();
    let mut programs = compiled.layers.iter();
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("layers[{i}]");
        match layer["id"].as_str() {
            None => out.error(Structure, format!("{path}.id"), "Expected a layer ID."),
            Some(id) if !ids.insert(id) => {
                out.error(DuplicateLayer, format!("{path}.id"), format!("Duplicate layer ID {id:?}."))
            }
            _ => {}
        }
        let parent = compiler.parents.parent(layer);
        if layer.get("ref").is_some() {
            for field in ["type", "source", "source-layer", "filter", "layout"] {
                if layer.get(field).is_some() {
                    out.error(
                        InvalidReference,
                        format!("{path}.{field}"),
                        format!("A ref layer inherits {field} from its parent."),
                    );
                }
            }
        }
        if layer.get("filter").is_some_and(J::is_null) {
            out.error(Structure, format!("{path}.filter"), "Expected a filter.");
        }
        if layer.get("ref").is_some() && parent.is_none_or(|p| p.get("ref").is_some() || !p["type"].is_string()) {
            out.error(
                InvalidReference,
                format!("{path}.ref"),
                "Expected a direct reference to an existing non-ref layer.",
            );
        }
        let get = |key| inherited(layer, parent, key).unwrap_or(&J::Null);
        let Some(ty) = get("type").as_str() else { continue };
        let program = programs.next().expect("compiler skips only layers without a string type");
        if matches!(program.ty, LayerType::Unsupported(_)) {
            out.error(Structure, format!("{path}.type"), format!("Unknown layer type {ty:?}."));
        }
        for key in ["minzoom", "maxzoom"] {
            if let Some(z) = layer.get(key)
                && !z.as_f64().is_some_and(|v| (0.0..=24.0).contains(&v))
            {
                out.error(ZoomRange, format!("{path}.{key}"), "Expected a zoom from 0 to 24.");
            }
        }
        if program.minzoom >= program.maxzoom {
            out.error(ZoomRange, format!("{path}.maxzoom"), "maxzoom must exceed minzoom.");
        }
        let source = if ty == "background" {
            // Background layers ignore source references but still require string fields.
            for field in ["source", "source-layer"] {
                if layer.get(field).is_some_and(|value| !value.is_string()) {
                    out.error(SourceType, format!("{path}.{field}"), "Expected a string.");
                }
            }
            &J::Null
        } else if let Some(id) = get("source").as_str() {
            unused.remove(id);
            let source = &style["sources"][id];
            if source.is_null() {
                out.error(UnknownSource, format!("{path}.source"), format!("Source {id:?} is not declared."));
            } else if let Some(kind) = source["type"].as_str().filter(|t| known_source(t)) {
                let allowed = match ty {
                    "raster" => matches!(kind, "raster" | "video" | "image"),
                    "hillshade" | "color-relief" => kind == "raster-dem",
                    _ => matches!(kind, "vector" | "geojson"),
                };
                if !allowed {
                    out.error(SourceType, format!("{path}.source"), format!("{ty} cannot use a {kind} source."));
                }
                if kind == "vector" && !get("source-layer").is_string() {
                    out.error(Structure, format!("{path}.source-layer"), "Vector layers require a source-layer name.");
                } else if kind != "vector" && !get("source-layer").is_null() {
                    out.error(
                        SourceType,
                        format!("{path}.source-layer"),
                        "Only vector sources have named source layers.",
                    );
                }
            }
            source
        } else {
            out.error(Structure, format!("{path}.source"), "Expected a source name.");
            &J::Null
        };
        let context = DeclarationContext { path: &path, ty, source, layout: get("layout"), paint: &layer["paint"] };
        for section in ["layout", "paint"] {
            if let Some(props) = layer.get(section) {
                out.properties(section, props, &context);
            }
        }
        if lint {
            check_filter(&mut out, program, &path);
        }
    }
    for issue in issues {
        out.error(Compilation, format!("layers[{}].{}", issue.layer_index, issue.path), issue.message);
    }
    for id in unused {
        out.warn(UnusedSource, format!("sources[{id:?}]"), "No layer or terrain uses this source.");
    }
    (compiled, out.0)
}

fn check_sources<'a>(style: &'a J, lint: bool, out: &mut Report) -> BTreeSet<&'a str> {
    let mut unused = BTreeSet::new();
    if !style.is_object() {
        out.error(Structure, "$", "Expected a style object.");
        return unused;
    }
    if style["version"].as_f64() != Some(8.) {
        out.error(Version, "version", "Expected style version 8.");
    }
    document::root(out, style);
    if let Some(sources) = style["sources"].as_object() {
        for (id, source) in sources {
            out.source(id, source);
            if lint {
                unused.insert(id.as_str());
            }
        }
    } else {
        out.error(Structure, "sources", "Expected a source object.");
    }
    unused
}

fn check_filter(out: &mut Report, layer: &Layer, path: &str) {
    let Some(filter) = &layer.filter else { return };
    if matches!(filter.expr.node, Node::Literal(Value::Bool(true))) {
        out.warn(RedundantFilter, format!("{path}.filter"), "This filter always passes.");
    } else if layer.minzoom < layer.maxzoom
        // An overzoomed layer may filter at a lower tile zoom.
        && filter.filter_constraints(f64::NEG_INFINITY..f64::INFINITY).is_impossible()
    {
        out.warn(ImpossibleFilter, format!("{path}.filter"), "No feature can pass this filter at any zoom.");
    }
}
