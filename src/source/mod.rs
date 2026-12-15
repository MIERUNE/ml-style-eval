//! Read style source declarations. The caller supplies any remote TileJSON
//! document and handles network access and data decoding.

mod geojson;
mod tiled;

pub use geojson::{ClusterOptions, GeoJsonOptions, GeoJsonSource};
pub use tiled::{TileJson, TiledSource};

use serde_json::{Map, Value as Json};

/// A source declared in the style's `sources` object.
#[derive(Debug)]
#[non_exhaustive]
pub enum Source {
    /// Vector tiles containing named layers.
    Vector(TiledSource),
    /// Raster image tiles.
    Raster(TiledSource),
    /// Elevation tiles.
    RasterDem(TiledSource),
    /// Inline or remote GeoJSON.
    GeoJson(GeoJsonSource),
    /// An image positioned by four corners.
    Image(ImageSource),
    /// The original type name, or an empty string for a missing or invalid type.
    Unsupported(String),
}

impl Source {
    /// Take ownership so inline GeoJSON, URLs and tile lists can move into the source.
    pub fn parse(input: Json) -> Self {
        let Json::Object(mut fields) = input else { return Self::Unsupported(String::new()) };
        let Some(Json::String(kind)) = fields.remove("type") else { return Self::Unsupported(String::new()) };
        match kind.as_str() {
            "vector" => Self::Vector(TiledSource::parse(fields)),
            "raster" => Self::Raster(TiledSource::parse(fields)),
            "raster-dem" => Self::RasterDem(TiledSource::parse(fields)),
            "geojson" => Self::GeoJson(GeoJsonSource::parse(fields)),
            "image" => Self::Image(ImageSource::parse(fields)),
            _ => Self::Unsupported(kind),
        }
    }

    /// Tile metadata shared by vector, raster and elevation sources.
    pub fn tiled(&self) -> Option<&TiledSource> {
        match self {
            Self::Vector(source) | Self::Raster(source) | Self::RasterDem(source) => Some(source),
            _ => None,
        }
    }
}

fn take_url(fields: &mut Map<String, Json>) -> Option<String> {
    match fields.remove("url")? {
        Json::String(url) => Some(url),
        _ => None,
    }
}

/// An image placed at four geographic corners.
#[derive(Debug)]
pub struct ImageSource {
    /// Location of the image resource.
    pub url: String,
    /// Longitude and latitude, clockwise from the top left.
    pub coordinates: [[f64; 2]; 4],
}

impl ImageSource {
    fn parse(mut fields: Map<String, Json>) -> Self {
        let url = take_url(&mut fields).unwrap_or_default();
        let corners = fields.get("coordinates").unwrap_or(&Json::Null);
        let coordinates = std::array::from_fn(|corner| {
            std::array::from_fn(|axis| corners[corner][axis].as_f64().unwrap_or_default())
        });
        Self { url, coordinates }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as J, json};

    fn tiled(src: J) -> TiledSource {
        match Source::parse(src) {
            Source::Vector(t) | Source::Raster(t) | Source::RasterDem(t) => t,
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn sources_are_read_by_type() {
        let source = |ty: &str| Source::parse(json!({"type": ty, "url": "/x"}));
        assert!(matches!(source("vector"), Source::Vector(_)));
        assert!(matches!(source("raster"), Source::Raster(_)));
        assert!(matches!(source("raster-dem"), Source::RasterDem(_)));
        assert!(matches!(source("geojson"), Source::GeoJson(_)));
        assert!(matches!(source("image"), Source::Image(_)));
        assert!(matches!(source("video"), Source::Unsupported(ty) if ty == "video"));
        assert!(source("raster-dem").tiled().is_some() && source("image").tiled().is_none());
    }

    #[test]
    fn tilejson_tile_size_and_encoding() {
        // Style fields override the TileJSON raster size and DEM encoding.
        let tj = json!({"tiles": ["t/{z}/{x}/{y}.webp"], "tileSize": 512, "encoding": "terrarium"});
        let from_tilejson = tiled(json!({"type": "raster-dem", "url": "x"})).tile_json(Some(&tj));
        assert_eq!((from_tilejson.tile_size, from_tilejson.dem_encoding()), (512.0, "terrarium"));
        let overridden = tiled(json!({"type": "raster-dem", "url": "x", "tileSize": 256, "encoding": "mapbox"}))
            .tile_json(Some(&tj));
        assert_eq!((overridden.tile_size, overridden.dem_encoding()), (256.0, "mapbox"));
        assert_eq!(tiled(json!({"type": "raster-dem", "tiles": []})).tile_json(None).dem_encoding(), "mapbox");
    }

    #[test]
    fn listed_tiles_skip_the_tilejson() {
        let listed = tiled(json!({"type": "vector", "url": "/x.json", "tiles": ["/t/{z}/{x}/{y}"], "minzoom": null}));
        assert_eq!(listed.url, None);
        assert_eq!(listed.tile_json(None).tiles, ["/t/{z}/{x}/{y}"]);
        assert_eq!(tiled(json!({"type": "vector", "url": "/x.json"})).url.as_deref(), Some("/x.json"));
    }

    #[test]
    fn dem_factors_come_from_the_style_source() {
        let src = tiled(json!({"type": "raster-dem", "url": "x", "redFactor": 2, "baseShift": -1}));
        assert_eq!(src.dem_factors, [2.0, 1.0, 1.0, -1.0]);
    }

    #[test]
    fn geojson_data_is_moved_out_with_the_options() {
        let src = Source::parse(json!({
            "type": "geojson", "data": "/a.geojson", "maxzoom": 10, "cluster": true, "clusterRadius": 0,
            "clusterProperties": {"sum": ["+", ["get", "n"]]}, "filter": ["==", ["get", "k"], 1]
        }));
        let Source::GeoJson(g) = src else { panic!() };
        assert_eq!(g.data, json!("/a.geojson"));
        let cluster = g.options.cluster.unwrap();
        assert_eq!((cluster.max_zoom, cluster.min_points, cluster.radius), (9, 2, 50.0));
        assert_eq!(cluster.properties.len(), 1);
        assert!(g.options.filter.is_some());
        let empty = GeoJsonOptions::parse(&json!({"filter": []}));
        assert!(empty.filter.is_none() && empty.cluster.is_none());
    }

    #[test]
    fn image_coordinates_default_independently() {
        let source = Source::parse(json!({"type":"image", "coordinates":[[1,2], [3], [null,4]]}));
        let Source::Image(image) = source else { panic!() };
        assert_eq!(image.coordinates, [[1., 2.], [3., 0.], [0., 4.], [0., 0.]]);
    }

    #[test]
    fn null_and_invalid_tile_overrides_are_distinct() {
        let style = tiled(json!({"type":"raster", "url":"tiles.json", "tiles":null,
                                "minzoom":null, "maxzoom":"bad", "bounds":[1,2]}));
        // Presence of the tiles field controls fetching, even when its value is null.
        assert!(style.url.is_none());
        let document = json!({"tiles":["template"], "minzoom":5, "maxzoom":16, "bounds":[1,2,3,4]});
        let merged = style.tile_json(Some(&document));
        assert_eq!(merged.tiles, ["template"]);
        assert_eq!((merged.minzoom, merged.maxzoom), (5, 22));
        assert_eq!(merged.bounds, None);
    }
}
