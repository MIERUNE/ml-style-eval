//! Interpolate in the requested color space and return premultiplied sRGB.

use super::spaces::{
    hcl_to_rgb, lab_to_rgb, oklab_to_rgb, oklch_to_rgb, rgb_to_hcl, rgb_to_lab, rgb_to_oklab, rgb_to_oklch,
};
use super::{Color, ColorSpace};

impl Color {
    /// Blend from `from` at zero to `to` at one in the selected color space.
    pub fn interpolate(from: &Color, to: &Color, t: f64, space: ColorSpace) -> Color {
        Self::interpolate_components(from.components(space), to.components(space), t, space)
    }

    pub(crate) fn components(&self, space: ColorSpace) -> [f64; 4] {
        let rgb = self.unclipped_rgb();
        match space {
            ColorSpace::Rgb => rgb,
            ColorSpace::Lab => rgb_to_lab(rgb),
            ColorSpace::Hcl => rgb_to_hcl(rgb),
            ColorSpace::Oklab => rgb_to_oklab(rgb),
            ColorSpace::Oklch => rgb_to_oklch(rgb),
        }
    }

    pub(crate) fn interpolate_components(from: [f64; 4], to: [f64; 4], t: f64, space: ColorSpace) -> Color {
        let lerp = |a: f64, b: f64| a + t * (b - a);
        match space {
            ColorSpace::Rgb => {
                Color::new(lerp(from[0], to[0]), lerp(from[1], to[1]), lerp(from[2], to[2]), lerp(from[3], to[3]))
            }
            ColorSpace::Hcl => {
                let [h0, c0, l0, a0] = from;
                let [h1, c1, l1, a1] = to;
                let mut chroma = None;
                let hue = if !h0.is_nan() && !h1.is_nan() {
                    let mut dh = h1 - h0;
                    if h1 > h0 && dh > 180.0 {
                        dh -= 360.0;
                    } else if h1 < h0 && h0 - h1 > 180.0 {
                        dh += 360.0;
                    }
                    h0 + t * dh
                } else if !h0.is_nan() {
                    if l1 == 1.0 || l1 == 0.0 {
                        chroma = Some(c0);
                    }
                    h0
                } else if !h1.is_nan() {
                    if l0 == 1.0 || l0 == 0.0 {
                        chroma = Some(c1);
                    }
                    h1
                } else {
                    f64::NAN
                };
                let [r, g, b, a] = hcl_to_rgb([hue, chroma.unwrap_or(lerp(c0, c1)), lerp(l0, l1), lerp(a0, a1)]);
                Color::new(r, g, b, a)
            }
            ColorSpace::Lab => {
                let [r, g, b, a] = lab_to_rgb([
                    lerp(from[0], to[0]),
                    lerp(from[1], to[1]),
                    lerp(from[2], to[2]),
                    lerp(from[3], to[3]),
                ]);
                Color::new(r, g, b, a)
            }
            // Use the shorter hue arc and the CSS rules for alpha. See https://drafts.csswg.org/css-color-4/#interpolation.
            ColorSpace::Oklch => {
                let [l0, c0, h0, a0] = from;
                let [l1, c1, h1, a1] = to;
                let (mut hue0, mut hue1) = (if h0.is_nan() { h1 } else { h0 }, if h1.is_nan() { h0 } else { h1 });
                if hue1 - hue0 > 180.0 {
                    hue0 += 360.0;
                } else if hue1 - hue0 < -180.0 {
                    hue1 += 360.0;
                }
                let a = lerp(a0, a1);
                let div = if a == 0.0 { 1.0 } else { a };
                let [r, g, b, _] =
                    oklch_to_rgb([lerp(l0 * a0, l1 * a1) / div, lerp(c0 * a0, c1 * a1) / div, lerp(hue0, hue1), a]);
                Color::new(r, g, b, a)
            }
            ColorSpace::Oklab => {
                let [l0, x0, y0, a0] = from;
                let [l1, x1, y1, a1] = to;
                let a = lerp(a0, a1);
                let div = if a == 0.0 { 1.0 } else { a };
                let [r, g, b, _] = oklab_to_rgb([
                    lerp(l0 * a0, l1 * a1) / div,
                    lerp(x0 * a0, x1 * a1) / div,
                    lerp(y0 * a0, y1 * a1) / div,
                    a,
                ]);
                Color::new(r, g, b, a)
            }
        }
    }
}
