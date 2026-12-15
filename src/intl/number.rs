/// Formatting parameters accepted by `number-format`. Currency takes
/// precedence over the unit. The locale is retained for API compatibility.
pub struct NumberFormatOptions<'a> {
    pub locale: Option<&'a str>,
    pub currency: Option<&'a str>,
    pub unit: Option<&'a str>,
    pub min_fraction_digits: Option<f64>,
    pub max_fraction_digits: Option<f64>,
}

// Expression evaluation rejects out-of-range precision. Direct callers use
// the same limit to keep zero padding bounded.
const MAX_FRACTION_DIGITS: usize = 100;

impl NumberFormatOptions<'_> {
    pub(crate) fn validate_precision(&self) -> Result<(), String> {
        let (min, max) = (self.min_fraction_digits, self.max_fraction_digits);
        for (name, digits) in [("min-fraction-digits", min), ("max-fraction-digits", max)] {
            if let Some(value) = digits
                && !(0.0..=MAX_FRACTION_DIGITS as f64).contains(&value)
            {
                return Err(format!(
                    "'number-format' option '{name}' must be between 0 and {MAX_FRACTION_DIGITS}, but received {}.",
                    crate::value::js_number_to_string(value)
                ));
            }
        }
        if let (Some(min), Some(max)) = (min, max)
            && min.floor() > max.floor()
        {
            return Err(format!(
                "'number-format' option 'min-fraction-digits' ({min}) cannot exceed 'max-fraction-digits' ({max})."
            ));
        }
        Ok(())
    }

    fn fraction_bounds(&self, default_min: usize, default_max: usize) -> (usize, usize) {
        let bounded = |value: f64| (value as usize).min(MAX_FRACTION_DIGITS);
        let max = self.max_fraction_digits.map_or(default_max, bounded);
        // An explicit maximum may reduce the currency's usual precision.
        let min = self.min_fraction_digits.map_or(default_min.min(max), bounded);
        (min, max.max(min))
    }
}

/// Format a label with US digit grouping and decimal rounding. Units label
/// the supplied magnitude without scaling it, including percentages.
///
/// Direct calls honor an explicit zero digit limit. The style parser treats
/// a bare JSON zero as an absent option. Use `["literal", 0]` in a style
/// to request zero digits. This function clamps precision to 0–100 and
/// raises a conflicting maximum to the minimum. Expressions report an error
/// for conflicting or out-of-range limits.
pub fn format_number(number: f64, options: &NumberFormatOptions) -> String {
    if number.is_nan() {
        return "NaN".into();
    }
    let mut out = String::with_capacity(32);
    if number.is_sign_negative() {
        out.push('-');
    }
    let (default_min, default_max) = match options.currency {
        Some(code) => {
            let digits = append_currency(&mut out, code);
            (digits, digits)
        }
        None => (0, 3),
    };
    if number.is_infinite() {
        out.push('∞');
    } else {
        let (min, max) = options.fraction_bounds(default_min, default_max);
        append_decimal(&mut out, number.abs(), min, max);
    }
    if options.currency.is_none()
        && let Some(unit) = options.unit
    {
        append_unit(&mut out, unit);
    }
    out
}

// Append the prefix and return the currency's default fraction digit count.
fn append_currency(out: &mut String, code: &str) -> usize {
    if code.eq_ignore_ascii_case("USD") {
        out.push('$');
    } else if code.eq_ignore_ascii_case("EUR") {
        out.push('€');
    } else if code.eq_ignore_ascii_case("JPY") {
        out.push('¥');
        return 0;
    } else if code.eq_ignore_ascii_case("GBP") {
        out.push('£');
    } else {
        out.extend(code.chars().map(|ch| ch.to_ascii_uppercase()));
        out.push('\u{a0}');
        if code.eq_ignore_ascii_case("KRW") {
            return 0;
        }
    }
    2
}

fn append_unit(out: &mut String, unit: &str) {
    let suffix = match unit {
        "meter" => " m",
        "kilometer" => " km",
        "centimeter" => " cm",
        "millimeter" => " mm",
        "mile" => " mi",
        "foot" => " ft",
        "inch" => " in",
        "yard" => " yd",
        "kilogram" => " kg",
        "gram" => " g",
        "second" => " sec",
        "minute" => " min",
        "hour" => " hr",
        "kilobyte" => " kB",
        "megabyte" => " MB",
        "gigabyte" => " GB",
        "celsius" => "°C",
        "fahrenheit" => "°F",
        "degree" => " deg",
        "percent" => "%",
        other => {
            out.push(' ');
            other
        }
    };
    out.push_str(suffix);
}

// Round the shortest decimal spelling so 1.005 becomes 1.01 at two places.
// Return the decimal point's position after any carry into the integer part.
fn round_fraction(digits: &mut Vec<u8>, max: usize) -> usize {
    let Some(point) = digits.iter().position(|&digit| digit == b'.') else { return digits.len() };
    let cutoff = point + 1 + max;
    let Some(&next) = digits.get(cutoff) else { return point };
    digits.truncate(cutoff);
    if next < b'5' {
        return point;
    }
    for digit in digits.iter_mut().rev() {
        match *digit {
            b'.' => continue,
            b'9' => *digit = b'0',
            _ => {
                *digit += 1;
                return point;
            }
        }
    }
    digits.insert(0, b'1');
    point + 1
}

fn append_decimal(out: &mut String, magnitude: f64, min: usize, max: usize) {
    // A finite nonnegative magnitude prints as ASCII digits with an optional point.
    let mut digits = magnitude.to_string().into_bytes();
    let whole = round_fraction(&mut digits, max);
    for (i, &digit) in digits[..whole].iter().enumerate() {
        if i != 0 && (whole - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(char::from(digit));
    }
    let fraction = digits.get(whole + 1..).unwrap_or_default();
    let keep = fraction.iter().rposition(|&d| d != b'0').map_or(0, |i| i + 1);
    if keep != 0 || min != 0 {
        out.push('.');
        out.extend(fraction[..keep].iter().copied().map(char::from));
        out.extend(std::iter::repeat_n('0', min.saturating_sub(keep)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(value: f64, min: Option<f64>, max: Option<f64>) -> String {
        format_number(
            value,
            &NumberFormatOptions {
                locale: None,
                currency: None,
                unit: None,
                min_fraction_digits: min,
                max_fraction_digits: max,
            },
        )
    }

    #[test]
    fn decimal_groups_integer_digits_after_rounding() {
        assert_eq!(decimal(123456.789, None, None), "123,456.789");
        assert_eq!(decimal(-1234.0, None, None), "-1,234");
        assert_eq!(decimal(999999.9999, None, None), "1,000,000");
        assert_eq!(decimal(987654321.234567, Some(2.0), Some(4.0)), "987,654,321.2346");
    }

    #[test]
    fn decimal_rounds_halfway_values_away_from_zero() {
        assert_eq!(decimal(0.5, None, Some(0.0)), "1");
        assert_eq!(decimal(-0.5, None, Some(0.0)), "-1");
        assert_eq!(decimal(1.005, None, Some(2.0)), "1.01");
        assert_eq!(decimal(-1.005, None, Some(2.0)), "-1.01");
        assert_eq!(decimal(0.0001, None, None), "0");
    }

    #[test]
    fn minimum_precision_pads_while_maximum_only_limits_digits() {
        assert_eq!(decimal(987654321.234567, Some(15.0), Some(20.0)), "987,654,321.234567000000000");
        assert_eq!(decimal(1.5, None, Some(f64::INFINITY)), "1.5");
        assert_eq!(decimal(1.5, Some(4.0), None), "1.5000");
    }

    #[test]
    fn decimal_carry_and_affix_precedence() {
        let mut options = NumberFormatOptions {
            locale: Some("de"),
            currency: Some("usd"),
            unit: Some("mile"),
            min_fraction_digits: None,
            max_fraction_digits: None,
        };
        assert_eq!(format_number(-999.995, &options), "-$1,000.00");
        options.currency = Some("krw");
        assert_eq!(format_number(9.5, &options), "KRW\u{a0}10");
        options.currency = None;
        assert_eq!(format_number(12.5, &options), "12.5 mi");
        options.unit = Some("percent");
        assert_eq!(format_number(0.125, &options), "0.125%");
        assert_eq!(format_number(f64::NEG_INFINITY, &options), "-∞%");
        assert_eq!(format_number(f64::NAN, &options), "NaN");
    }

    #[test]
    fn currency_precision_distinguishes_absent_options_from_expressions_returning_zero() {
        use crate::{EvalCtx, create_expression};
        use serde_json::json;

        for (value, options, expected) in [
            (-0.0, json!({"currency":"USD"}), "-$0.00"),
            (1.65, json!({"currency":"USD","max-fraction-digits":1}), "$1.7"),
            (1.65, json!({"currency":"USD","max-fraction-digits":0}), "$1.65"),
            (1.65, json!({"currency":"USD","max-fraction-digits":["literal",0]}), "$2"),
            (1.0, json!({"currency":"USD","min-fraction-digits":["literal",0]}), "$1"),
            (1.0, json!({"currency":"USD","min-fraction-digits":3}), "$1.000"),
        ] {
            let input = json!(["number-format", value, options]);
            let expr = create_expression(&input, &json!({"type":"string"}), None).unwrap();
            let formatted = expr.evaluate_without_error_handling(&mut EvalCtx::default()).unwrap();
            assert_eq!(formatted.as_str(), Some(expected), "{input}");
        }
    }

    #[test]
    fn conflicting_precision_is_reported_for_constant_and_dynamic_options() {
        use crate::{EvalCtx, Globals, create_expression};
        use serde_json::json;

        let input = |max| json!(["number-format", 1.65, {"min-fraction-digits":2, "max-fraction-digits":max}]);
        let spec = json!({"type":"string"});
        let errors = create_expression(&input(json!(1)), &spec, None).unwrap_err();
        assert!(errors[0].message.contains("min-fraction-digits") && errors[0].message.contains("max-fraction-digits"));
        let expr = create_expression(&input(json!(["zoom"])), &spec, None).unwrap();
        let mut ctx = EvalCtx { globals: Globals { zoom: 1., ..Default::default() }, ..Default::default() };
        let error = expr.evaluate_without_error_handling(&mut ctx).unwrap_err();
        assert_eq!(error.path, "[2]");
        assert_eq!(error.message, errors[0].message);
        ctx.globals.zoom = 2.;
        assert!(expr.evaluate_without_error_handling(&mut ctx).is_ok());
    }

    #[test]
    fn number_format_checks_precision_before_allocating() {
        use crate::{EvalCtx, Feature, Properties, Value, create_expression};
        use serde_json::json;

        let spec = json!({"type":"string"});
        for key in ["min-fraction-digits", "max-fraction-digits"] {
            let input = |digits| json!(["number-format", 1, {(key): digits}]);
            assert!(create_expression(&input(json!(100)), &spec, None).is_ok());
            assert!(create_expression(&input(json!(1e30)), &spec, None).is_err());
            let nested = json!(["concat", "value ", input(json!(["get", "digits"]))]);
            let expr = create_expression(&nested, &spec, None).unwrap();
            let Value::Object(props) = Value::from_json(&json!({"digits":101})) else { unreachable!() };
            let feature = Feature { properties: Properties::Object(props), ..Default::default() };
            let mut ctx = EvalCtx { feature: Some(&feature), ..Default::default() };
            let error = expr.evaluate_without_error_handling(&mut ctx).unwrap_err();
            assert_eq!(error.path, "[2][2]");
            assert!(error.message.contains(key) && error.message.contains("101"), "{error:?}");
        }
    }
}
