//! Numeric coercion shared by expressions, legacy stop keys and CSS colors.

/// Style expressions switch to exponent notation outside [1e-6, 1e21).
/// Equally short decimal representations use the even last digit.
pub fn js_number_to_string(number: f64) -> String {
    let mut out = String::new();
    write_js_number(&mut out, number).expect("writing to a String cannot fail");
    out
}

pub(super) fn write_js_number(out: &mut impl std::fmt::Write, number: f64) -> std::fmt::Result {
    if number == 0.0 {
        return out.write_str("0");
    }
    if number.is_infinite() {
        return out.write_str(if number.is_sign_negative() { "-Infinity" } else { "Infinity" });
    }
    if number.is_nan() {
        return out.write_str("NaN");
    }
    // Rust Display rounds shortest decimal ties away from zero. Use the same
    // ties-to-even digits as JSON, then apply the ECMAScript notation thresholds.
    let mut buffer = zmij::Buffer::new();
    let text = buffer.format_finite(number);
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return out.write_str(text.strip_suffix(".0").unwrap_or(text));
    };
    let exponent: i32 = exponent.parse().expect("decimal exponent");
    if !(-6..21).contains(&exponent) {
        return write!(out, "{mantissa}e{exponent:+}");
    }
    let digits = if let Some(unsigned) = mantissa.strip_prefix('-') {
        out.write_char('-')?;
        unsigned
    } else {
        mantissa
    };
    let (first, rest) = digits.split_once('.').unwrap_or((digits, ""));
    if exponent < 0 {
        out.write_str("0.")?;
        for _ in 1..-exponent {
            out.write_char('0')?;
        }
        out.write_str(first)?;
        return out.write_str(rest);
    }
    out.write_str(first)?;
    let places = exponent as usize;
    if places < rest.len() {
        write!(out, "{}.{}", &rest[..places], &rest[places..])
    } else {
        out.write_str(rest)?;
        for _ in rest.len()..places {
            out.write_char('0')?;
        }
        Ok(())
    }
}

/// Parse numeric style input. Empty strings give zero, invalid strings give NaN.
/// Hexadecimal, octal and binary integers must fit in a u64.
pub(crate) fn js_string_to_number(input: &str) -> f64 {
    let text = input.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    match text {
        "" => return 0.0,
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }

    let radix = match text.as_bytes() {
        [b'0', b'x' | b'X', ..] => Some(16),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'b' | b'B', ..] => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        return u64::from_str_radix(&text[2..], radix).map_or(f64::NAN, |integer| integer as f64);
    }
    // Rust's float parser also accepts abbreviations such as "inf".
    if text.bytes().any(|ch| ch.is_ascii_alphabetic() && !matches!(ch, b'e' | b'E')) {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

/// Halfway values round toward positive infinity. Adding 0.5 before
/// taking the floor would round the float just below 0.5 up to 1.
pub fn js_round(value: f64) -> f64 {
    let lower = value.floor();
    if value - lower >= 0.5 { (lower + 1.0).copysign(value) } else { lower }
}

pub(crate) fn js_pow(b: f64, e: f64) -> f64 {
    if e.is_nan() || (b.abs() == 1.0 && e.is_infinite()) { f64::NAN } else { b.powf(e) }
}

// Math.min/max propagate NaN and order -0 below +0. Rust's min/max
// can return either zero for a tie, depending on the target.
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    -js_min(-a, -b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_and_max_preserve_signed_zero_and_propagate_nan() {
        for (a, b) in [(0., -0.), (-0., 0.)] {
            assert_eq!(js_min(a, b).to_bits(), (-0.0f64).to_bits());
            assert_eq!(js_max(a, b).to_bits(), 0.0f64.to_bits());
        }
        for (a, b) in [(f64::NAN, 1.), (1., f64::NAN)] {
            assert!(js_min(a, b).is_nan());
            assert!(js_max(a, b).is_nan());
        }
    }

    #[test]
    fn decimal_and_exponent_boundaries() {
        for (number, expected) in [
            (-0., "0"),
            (1., "1"),
            (-1.5, "-1.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (123456.789, "123456.789"),
            (1e15 + 0.25, "1000000000000000.2"),
            (-(1e15 + 0.25), "-1000000000000000.2"),
            (-1.23456789e-6, "-0.00000123456789"),
            (1.2345678901234567e19, "12345678901234567000"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (-1.25e21, "-1.25e+21"),
            (1e-6, "0.000001"),
            (1.5e-7, "1.5e-7"),
            (f64::from_bits(1), "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (f64::NAN, "NaN"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(js_number_to_string(number), expected);
        }
    }

    #[test]
    fn input_whitespace_bases_and_infinity() {
        for (text, expected) in [
            ("", 0.),
            (" 12 ", 12.),
            ("\u{feff} -2e2 ", -200.),
            ("0xFf", 255.),
            ("0O17", 15.),
            ("0b11", 3.),
            ("+Infinity", f64::INFINITY),
            ("-Infinity", f64::NEG_INFINITY),
        ] {
            assert_eq!(js_string_to_number(text), expected);
        }
        for text in ["abc", "inf", "infinity", "0x", "0b2", "1px"] {
            assert!(js_string_to_number(text).is_nan(), "{text}");
        }
    }

    #[test]
    fn rounding_near_a_tie() {
        assert_eq!(js_round(-2.5), -2.0);
        for n in [-0.5, -0.25, -0.0] {
            assert_eq!(js_round(n).to_bits(), (-0.0_f64).to_bits());
        }
        assert_eq!(js_round(0.5_f64.next_down()), 0.0);
        assert_eq!(js_round(0.5), 1.0);
    }
}
