//! Type names and assignment rules for MapLibre expressions.

use alloc::boxed::Box;
use alloc::string::String;
use core::{fmt, mem::discriminant};

/// Static type of an expression.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Type {
    /// Null value.
    Null,
    /// Double-precision number.
    Number,
    /// Text.
    String,
    /// Boolean value.
    Boolean,
    /// Style color.
    Color,
    /// Projection transition.
    ProjectionDefinition,
    /// Object with string keys.
    Object,
    /// A value whose concrete type is determined at runtime.
    Value,
    /// Array with an item type and optional fixed length.
    Array(Box<Type>, Option<usize>),
    /// Expression that always signals an error.
    Error,
    /// Text comparison settings.
    Collator,
    /// Styled text and inline images.
    Formatted,
    /// Four edge insets.
    Padding,
    /// Sequence of numbers.
    NumberArray,
    /// Sequence of colors.
    ColorArray,
    /// Image name and availability.
    ResolvedImage,
    /// Anchor names paired with offsets.
    VariableAnchorOffsetCollection,
}

impl Type {
    /// Construct an array type with an optional length constraint.
    pub fn array(item: Type, n: Option<usize>) -> Type {
        Type::Array(Box::new(item), n)
    }

    /// Style Spec type name without array constraints.
    pub fn kind(&self) -> &'static str {
        match self {
            Type::Null => "null",
            Type::Number => "number",
            Type::String => "string",
            Type::Boolean => "boolean",
            Type::Color => "color",
            Type::ProjectionDefinition => "projectionDefinition",
            Type::Object => "object",
            Type::Value => "value",
            Type::Array(..) => "array",
            Type::Error => "error",
            Type::Collator => "collator",
            Type::Formatted => "formatted",
            Type::Padding => "padding",
            Type::NumberArray => "numberArray",
            Type::ColorArray => "colorArray",
            Type::ResolvedImage => "resolvedImage",
            Type::VariableAnchorOffsetCollection => "variableAnchorOffsetCollection",
        }
    }

    /// Compare outer types, ignoring array element and length constraints.
    pub fn has_same_kind(&self, other: &Type) -> bool {
        discriminant(self) == discriminant(other)
    }

    pub(crate) fn is_interpolatable(&self) -> bool {
        match self {
            Self::Number
            | Self::ProjectionDefinition
            | Self::Color
            | Self::Padding
            | Self::NumberArray
            | Self::ColorArray
            | Self::VariableAnchorOffsetCollection => true,
            Self::Array(item, Some(_)) => **item == Self::Number,
            _ => false,
        }
    }

    /// Compare singleton types by identity. MapLibre gives each array type a distinct identity.
    pub(crate) fn is_identical_to(&self, other: &Type) -> bool {
        !matches!(self, Type::Array(..)) && self == other
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::Array(item, length) = self else { return f.write_str(self.kind()) };
        if length.is_none() && **item == Self::Value {
            return f.write_str("array");
        }
        write!(f, "array<{item}")?;
        if let Some(length) = length {
            write!(f, ", {length}")?;
        }
        f.write_str(">")
    }
}

// These variants can be used as ordinary style values. Collators are
// operator inputs, and arrays must also have an admissible element type.
fn admits_value(mut actual: &Type) -> bool {
    while let Type::Array(element, _) = actual {
        actual = element;
    }
    matches!(
        actual,
        Type::Value
            | Type::Error
            | Type::Null
            | Type::Number
            | Type::String
            | Type::Boolean
            | Type::Color
            | Type::ProjectionDefinition
            | Type::Object
            | Type::Formatted
            | Type::Padding
            | Type::NumberArray
            | Type::ColorArray
            | Type::ResolvedImage
            | Type::VariableAnchorOffsetCollection
    )
}

pub(crate) fn is_subtype(mut expected: &Type, mut actual: &Type) -> bool {
    loop {
        if matches!(actual, Type::Error) {
            return true;
        }
        if matches!(expected, Type::Value) {
            return admits_value(actual);
        }
        let Type::Array(wanted_item, wanted_length) = expected else {
            return expected.has_same_kind(actual);
        };
        let Type::Array(item, length) = actual else { return false };
        if wanted_length.is_some() && wanted_length != length {
            return false;
        }
        // A literal empty array has no elements to check.
        if *length == Some(0) && **item == Type::Value {
            return true;
        }
        expected = wanted_item;
        actual = item;
    }
}

/// Return a diagnostic if the declared type cannot receive the supplied type.
pub fn check_subtype(expected: &Type, t: &Type) -> Option<String> {
    (!is_subtype(expected, t)).then(|| format!("Expected {expected} but found {t} instead."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_each_array_length_before_its_element_type() {
        let row = Type::array(Type::Number, Some(2));
        let matrix = Type::array(row.clone(), None);
        let valid = Type::array(row, Some(3));
        let wrong_width = Type::array(Type::array(Type::Number, Some(3)), Some(2));
        assert!(is_subtype(&matrix, &valid));
        assert!(!is_subtype(&matrix, &wrong_width));
        let empty = Type::array(Type::Value, Some(0));
        assert!(is_subtype(&matrix, &empty));
        assert!(!is_subtype(&Type::array(Type::Number, Some(1)), &empty));
    }

    #[test]
    fn rejects_collators_inside_plain_values() {
        assert!(!is_subtype(&Type::Value, &Type::array(Type::array(Type::Collator, None), None)));
        assert!(is_subtype(&Type::Value, &Type::array(Type::array(Type::Error, None), None)));
    }
}

#[cfg(feature = "archive")]
variants!(Type {
    0 => Null,
    1 => Number,
    2 => String,
    3 => Boolean,
    4 => Color,
    5 => ProjectionDefinition,
    6 => Object,
    7 => Value,
    8 => Array(a, b),
    9 => Error,
    10 => Collator,
    11 => Formatted,
    12 => Padding,
    13 => NumberArray,
    14 => ColorArray,
    15 => ResolvedImage,
    16 => VariableAnchorOffsetCollection,
});
