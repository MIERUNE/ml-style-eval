//! CSS color parsing and interpolation between Style Spec color spaces.

mod css;
mod interpolation;
mod named;
mod spaces;

use super::value::{js_number_to_string, js_round};
pub use css::parse_css_color;

/// Color stored as sRGB channels scaled by alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    extra: Extra,
}

/// Non-premultiplied components kept besides the premultiplied ones. One array holds both
/// cases since a color with alpha 0 outside sRGB keeps its clipped components anyway.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Extra {
    None,
    /// Constructed with alpha 0: the components would be lost (needed for interpolation).
    Original([f64; 4]),
    /// Outside sRGB: clipped to it channel by channel, but interpolates from where it is.
    Unclipped([f64; 4]),
    /// Both: the original components are the unclipped ones clipped to sRGB.
    UnclippedOriginal([f64; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSpace {
    Rgb,
    Hcl,
    Lab,
    Oklch,
    Oklab,
}

impl Color {
    pub const BLACK: Color = Color::premultiplied(0.0, 0.0, 0.0, 1.0);
    pub const TRANSPARENT: Color = Color::premultiplied(0.0, 0.0, 0.0, 0.0);

    pub const fn premultiplied(r: f64, g: f64, b: f64, a: f64) -> Color {
        Color { r, g, b, a, extra: Extra::None }
    }

    pub fn new(r: f64, g: f64, b: f64, a: f64) -> Color {
        let unclipped = [r, g, b].iter().any(|v| *v < 0.0 || *v > 1.0);
        let extra = match (unclipped, a == 0.0) {
            (false, false) => Extra::None,
            (false, true) => Extra::Original([r, g, b, a]),
            (true, false) => Extra::Unclipped([r, g, b, a]),
            (true, true) => Extra::UnclippedOriginal([r, g, b, a]),
        };
        let [r, g, b] = if unclipped { [r, g, b].map(clip) } else { [r, g, b] };
        Color { r: r * a, g: g * a, b: b * a, a, extra }
    }

    fn original(&self) -> Option<[f64; 4]> {
        match self.extra {
            Extra::Original(o) => Some(o),
            Extra::UnclippedOriginal([r, g, b, a]) => Some([clip(r), clip(g), clip(b), a]),
            Extra::None | Extra::Unclipped(_) => None,
        }
    }

    pub fn parse(input: &str) -> Option<Color> {
        parse_css_color(input).map(|[r, g, b, a]| Color::new(r, g, b, a))
    }

    /// Read the visible sRGB channels before alpha multiplication.
    pub fn rgb(&self) -> [f64; 4] {
        if let Some(o) = self.original() {
            return o;
        }
        let f = if self.a == 0.0 { f64::INFINITY } else { self.a };
        [self.r / f, self.g / f, self.b / f, self.a]
    }

    fn unclipped_rgb(&self) -> [f64; 4] {
        match self.extra {
            Extra::Unclipped(u) | Extra::UnclippedOriginal(u) => u,
            Extra::None | Extra::Original(_) => self.rgb(),
        }
    }

    pub fn to_css_string(&self) -> String {
        let [r, g, b, a] = self.rgb();
        format!(
            "rgba({},{},{},{})",
            js_number_to_string(js_round(r * 255.0)),
            js_number_to_string(js_round(g * 255.0)),
            js_number_to_string(js_round(b * 255.0)),
            js_number_to_string(a)
        )
    }
}

fn clip(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}
