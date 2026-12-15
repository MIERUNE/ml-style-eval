//! Resolve inline source fields against an optional TileJSON document.

use serde_json::{Map, Value as Json};

const TILE_FIELDS: [&str; 7] = ["tiles", "minzoom", "maxzoom", "scheme", "bounds", "tileSize", "encoding"];

/// A vector, raster or raster-dem source before TileJSON resolution.
#[derive(Debug)]
pub struct TiledSource {
    /// URL to fetch when the style omits the `tiles` field.
    pub url: Option<String>,
    /// Red, green and blue factors followed by the base shift. These come
    /// exclusively from the style's raster-dem declaration.
    pub dem_factors: [f64; 4],
    overrides: Map<String, Json>,
}

impl TiledSource {
    pub(super) fn parse(mut fields: Map<String, Json>) -> Self {
        let url = if fields.contains_key("tiles") { None } else { super::take_url(&mut fields) };
        let factor = |key: &str, default| fields.get(key).and_then(Json::as_f64).unwrap_or(default);
        let dem_factors =
            [factor("redFactor", 1.0), factor("greenFactor", 1.0), factor("blueFactor", 1.0), factor("baseShift", 0.0)];
        let overrides = TILE_FIELDS
            .into_iter()
            .filter_map(|key| fields.remove_entry(key))
            .filter(|(_, value)| !value.is_null())
            .collect();
        Self { url, dem_factors, overrides }
    }

    /// Resolve each field before checking its type. A null style field lets
    /// the document supply a value. An invalid non-null field masks the
    /// document and falls back to the field's default.
    pub fn tile_json(&self, doc: Option<&Json>) -> TileJson {
        let field = |key: &str| self.overrides.get(key).or_else(|| doc?.get(key));
        let number = |key, default| field(key).and_then(Json::as_f64).unwrap_or(default);
        let tiles = field("tiles")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect();
        TileJson {
            tiles,
            minzoom: number("minzoom", 0.0) as u8,
            maxzoom: number("maxzoom", 22.0) as u8,
            tms: field("scheme").and_then(Json::as_str) == Some("tms"),
            bounds: field("bounds").and_then(parse_bounds),
            tile_size: number("tileSize", 512.0),
            encoding: field("encoding").and_then(Json::as_str).map(str::to_owned),
        }
    }
}

fn parse_bounds(value: &Json) -> Option<[f64; 4]> {
    let [west, south, east, north, ..] = value.as_array()?.as_slice() else { return None };
    Some([west.as_f64()?, south.as_f64()?, east.as_f64()?, north.as_f64()?])
}

/// Effective tile metadata after applying the style's overrides.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TileJson {
    /// Tile URL templates.
    pub tiles: Vec<String>,
    /// Lowest available tile zoom.
    pub minzoom: u8,
    /// Highest available tile zoom.
    pub maxzoom: u8,
    /// True for the `tms` scheme.
    pub tms: bool,
    /// West, south, east and north bounds in degrees.
    pub bounds: Option<[f64; 4]>,
    /// Tile side length in pixels.
    pub tile_size: f64,
    /// Encoding used for elevation tiles.
    pub encoding: Option<String>,
}

impl TileJson {
    /// Elevation encoding with the raster-dem default applied.
    pub fn dem_encoding(&self) -> &str {
        self.encoding.as_deref().unwrap_or("mapbox")
    }
}
