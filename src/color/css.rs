//! Parse color functions, hexadecimal colors and CSS keywords.

use super::named::named_color;
use super::spaces::{display_p3_to_rgb, hsl_to_rgb, oklab_to_rgb, oklch_to_rgb};

/// Parse a CSS color as non-premultiplied RGBA components.
pub fn parse_css_color(input: &str) -> Option<[f64; 4]> {
    let input = input.trim();
    if let Some(hex) = input.strip_prefix('#') {
        return hex_color(hex);
    }
    let lower;
    let text = if input.bytes().any(|b| b.is_ascii_uppercase() || !b.is_ascii()) {
        lower = input.to_lowercase();
        lower.as_str()
    } else {
        input
    };
    let Some((name, args)) = text.split_once('(') else {
        if text == "transparent" {
            return Some([0.0; 4]);
        }
        let [r, g, b] = named_color(text)?.map(|byte| f64::from(byte) / 255.0);
        return Some([r, g, b, 1.0]);
    };
    let args = args.strip_suffix(')')?;
    match name {
        "rgb" | "rgba" | "hsl" | "hsla" => rgb_or_hsl(args, name.starts_with("hsl")),
        "oklch" | "oklab" => {
            let polar = name == "oklch";
            let ([l, x, y], alpha) = space_args(args, false)?;
            let lightness = component(l, 1.0)?.clamp(0.0, 1.0);
            let second = component(x, 0.4)?;
            let alpha = component(alpha, 1.0)?.clamp(0.0, 1.0);
            Some(if polar {
                oklch_to_rgb([lightness, second.max(0.0), angle(y)?, alpha])
            } else {
                oklab_to_rgb([lightness, second, component(y, 0.4)?, alpha])
            })
        }
        "color" => {
            let rest = args.trim_start().strip_prefix("display-p3")?;
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            let ([r, g, b], alpha) = space_args(rest, false)?;
            Some(display_p3_to_rgb([
                component(r, 1.0)?,
                component(g, 1.0)?,
                component(b, 1.0)?,
                component(alpha, 1.0)?.clamp(0.0, 1.0),
            ]))
        }
        _ => None,
    }
}

fn hex_color(hex: &str) -> Option<[f64; 4]> {
    if !matches!(hex.len(), 3 | 4 | 6 | 8) || hex.starts_with('+') {
        return None;
    }
    let bits = u32::from_str_radix(hex, 16).ok()?;
    let bytes = match hex.len() {
        3 | 4 => {
            let rgba = if hex.len() == 3 { bits << 4 | 0xf } else { bits };
            [12, 8, 4, 0].map(|shift| (((rgba >> shift) & 0xfu32) * 17) as u8)
        }
        6 => (bits << 8 | 0xff).to_be_bytes(),
        _ => bits.to_be_bytes(),
    };
    Some(bytes.map(|byte| f64::from(byte) / 255.0))
}

type Arguments<'a> = ([&'a str; 3], &'a str);

// The two syntaxes are disjoint. A comma-separated call requires another
// comma before alpha. A space-separated call requires a slash there.
fn comma_args(body: &str) -> Option<Arguments<'_>> {
    let mut fields = body.split(',').map(|s| s.trim_ascii());
    let channels = [fields.next()?, fields.next()?, fields.next()?];
    let alpha = fields.next().unwrap_or("1");
    fields.next().is_none().then_some((channels, alpha))
}

fn space_args(body: &str, ascii: bool) -> Option<Arguments<'_>> {
    let (main, alpha) = body.split_once('/').unwrap_or((body, "1"));
    let mut fields =
        main.split(|c: char| if ascii { c.is_ascii_whitespace() } else { c.is_whitespace() }).filter(|s| !s.is_empty());
    let channels = [fields.next()?, fields.next()?, fields.next()?];
    let alpha = if ascii { alpha.trim_ascii() } else { alpha.trim() };
    fields.next().is_none().then_some((channels, alpha))
}

// Legacy RGB and HSL accept a trailing decimal point, unlike the newer
// CSS color functions below. Only decimal syntax is allowed.
fn legacy_number(text: &str) -> Option<f64> {
    if text.bytes().any(|c| !matches!(c, b'0'..=b'9' | b'e' | b'.' | b'+' | b'-')) {
        return None;
    }
    text.parse().ok()
}

fn rgb_or_hsl(body: &str, hsl: bool) -> Option<[f64; 4]> {
    let (channels, alpha) = if body.contains(',') { comma_args(body)? } else { space_args(body, true)? };
    let alpha = match alpha.strip_suffix('%') {
        Some(pct) => legacy_number(pct)? / 100.0,
        None => legacy_number(alpha)?,
    }
    .clamp(0.0, 1.0);
    let [a, b, c] = channels;
    if hsl {
        let hue = legacy_number(a.strip_suffix("deg").unwrap_or(a))?;
        let saturation = legacy_number(b.strip_suffix('%')?)?.clamp(0.0, 100.0);
        let lightness = legacy_number(c.strip_suffix('%')?)?.clamp(0.0, 100.0);
        return Some(hsl_to_rgb([hue, saturation, lightness, alpha]));
    }
    let percent = a.ends_with('%');
    let channel = |s: &str| -> Option<f64> {
        let value = if percent { legacy_number(s.strip_suffix('%')?)? / 100.0 } else { legacy_number(s)? / 255.0 };
        Some(value.clamp(0.0, 1.0))
    };
    Some([channel(a)?, channel(b)?, channel(c)?, alpha])
}

fn css_number(text: &str) -> Option<f64> {
    if !is_css_number(text) {
        return None;
    }
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn component(text: &str, scale: f64) -> Option<f64> {
    if text == "none" {
        return Some(0.0);
    }
    match text.strip_suffix('%') {
        Some(percent) => Some(css_number(percent)? / 100.0 * scale),
        None => css_number(text),
    }
}

fn angle(text: &str) -> Option<f64> {
    if text == "none" {
        return Some(0.0);
    }
    for (suffix, degrees) in [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / core::f64::consts::PI), ("turn", 360.0)] {
        if let Some(number) = text.strip_suffix(suffix) {
            return Some(css_number(number)? % (360.0 / degrees) * degrees);
        }
    }
    Some(css_number(text)? % 360.0)
}

/// Scan a signed decimal with an optional scientific exponent.
fn is_css_number(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mantissa, exp) = match s.split_once('e') {
        Some((m, e)) => (m, Some(e.strip_prefix(['+', '-']).unwrap_or(e))),
        None => (s, None),
    };
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((i, f)) => (i.is_empty() || digits(i)) && digits(f),
        None => digits(mantissa),
    };
    mantissa_ok && exp.is_none_or(digits)
}
