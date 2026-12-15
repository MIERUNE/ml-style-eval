//! Metadata shared by the generated declarations and caller-provided reference tables.
use serde_json::Value as J;

#[derive(Clone, Copy)]
pub(crate) enum Values<'a> {
    Static(&'static [&'static str]),
    Json(&'a J),
}

#[derive(Debug, Clone)]
pub(crate) enum EnumValues {
    Static(&'static [&'static str]),
    Owned(Vec<String>),
}

impl EnumValues {
    pub(crate) fn contains(&self, name: &str) -> bool {
        match self {
            Self::Static(values) => values.contains(&name),
            Self::Owned(values) => values.iter().any(|value| value == name),
        }
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &str> {
        let (static_values, owned_values) = match self {
            Self::Static(values) => (*values, &[][..]),
            Self::Owned(values) => (&[][..], values.as_slice()),
        };
        static_values.iter().copied().chain(owned_values.iter().map(String::as_str))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DefaultValue<'a> {
    Builtin(usize),
    Json(Option<&'a J>),
}

pub(crate) struct Spec<'a> {
    pub ty: &'a str,
    pub item: &'a str,
    pub length: Option<usize>,
    pub default: DefaultValue<'a>,
    pub values: Values<'a>,
    pub data_driven: bool,
    pub zoom: bool,
    pub interpolated: bool,
}

impl<'a> Spec<'a> {
    pub fn from_json(s: &'a J) -> Self {
        let expr = &s["expression"];
        Self {
            ty: s["type"].as_str().unwrap_or(""),
            item: s["value"].as_str().unwrap_or(""),
            length: s["length"].as_u64().map(|n| n as usize),
            default: DefaultValue::Json(s.get("default")),
            values: Values::Json(&s["values"]),
            data_driven: matches!(s["property-type"].as_str(), Some("data-driven" | "cross-faded-data-driven")),
            zoom: expr["parameters"].as_array().is_some_and(|p| p.iter().any(|v| v == "zoom")),
            interpolated: expr["interpolated"] == true,
        }
    }

    pub fn default_json(&self) -> Option<&'a J> {
        match self.default {
            DefaultValue::Json(d) => d,
            DefaultValue::Builtin(i) => Some(&crate::keys::DEFAULTS[i]),
        }
    }

    pub fn enum_values(&self) -> EnumValues {
        match self.values {
            Values::Static(values) => EnumValues::Static(values),
            Values::Json(J::Object(object)) => EnumValues::Owned(object.keys().cloned().collect()),
            Values::Json(J::Array(array)) => {
                EnumValues::Owned(array.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            }
            Values::Json(_) => EnumValues::Static(&[]),
        }
    }
}
