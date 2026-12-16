//! Select math explicitly. If a dependency links std, inherent f64 methods
//! can shadow extension traits even in a no_std build.
pub(crate) use libm::{
    acos, asin, atan, atan2, cbrt, ceil, cos, exp, floor, hypot, log as ln, pow as powf, sin, sqrt, tan, trunc,
};

pub(crate) fn powi(base: f64, exponent: i32) -> f64 {
    libm::pow(base, f64::from(exponent))
}

pub(crate) fn fract(x: f64) -> f64 {
    x - libm::trunc(x)
}
