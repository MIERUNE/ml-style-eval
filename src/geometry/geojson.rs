//! Decode spatial expression arguments and project input feature geometry.
//! Single and multi geometries expose the same sequence of components.

use super::{P as Position, SimpleGeometry};
use crate::GeometryType;
use crate::math;
use alloc::vec::Vec;
use core::slice;
use serde_json::Value as Json;

type Polygon = Vec<Vec<Position>>;

fn position(input: &Json) -> Option<Position> {
    let [longitude, latitude, extra @ ..] = input.as_array()?.as_slice() else { return None };
    // Altitude and any other ordinates must be numeric even though the
    // distance and containment calculations use only the first two.
    if !extra.iter().all(Json::is_number) {
        return None;
    }
    Some([longitude.as_f64()?, latitude.as_f64()?])
}

fn line(input: &Json) -> Option<Vec<Position>> {
    input.as_array()?.iter().map(position).collect()
}

fn polygon(input: &Json) -> Option<Polygon> {
    input.as_array()?.iter().map(line).collect()
}

enum Components<'a> {
    Points(&'a [Json]),
    Lines(&'a [Json]),
    Polygons(&'a [Json]),
}

fn components(geometry: &Json) -> Option<Components<'_>> {
    let coordinates = geometry.get("coordinates")?;
    Some(match geometry["type"].as_str()? {
        "Point" => Components::Points(slice::from_ref(coordinates)),
        "LineString" => Components::Lines(slice::from_ref(coordinates)),
        "Polygon" => Components::Polygons(slice::from_ref(coordinates)),
        "MultiPoint" => Components::Points(coordinates.as_array()?),
        "MultiLineString" => Components::Lines(coordinates.as_array()?),
        "MultiPolygon" => Components::Polygons(coordinates.as_array()?),
        _ => return None,
    })
}

fn visit(input: &Json, mut consume: impl FnMut(Components<'_>) -> Option<()>) -> Option<()> {
    let kind = input["type"].as_str()?;
    let features = match kind {
        "FeatureCollection" => input["features"].as_array()?.as_slice(),
        "Feature" => slice::from_ref(input),
        _ => return consume(components(input)?),
    };
    for feature in features {
        let geometry = feature.get("geometry")?;
        // Only a collection may skip null geometry. A missing field is invalid.
        if kind == "FeatureCollection" && geometry.is_null() {
            continue;
        }
        if geometry["type"] != "GeometryCollection" {
            consume(components(geometry)?)?;
        }
    }
    Some(())
}

pub(super) fn within_polygons(input: &Json) -> Option<Vec<Polygon>> {
    let mut polygons = Vec::new();
    let mut has_polygon_type = false;
    visit(input, |parts| {
        match parts {
            Components::Polygons(items) => {
                has_polygon_type = true;
                for item in items {
                    polygons.push(polygon(item)?);
                }
            }
            // A mixed collection must be valid in full. Check the other
            // geometries without allocating storage for their coordinates.
            Components::Points(items) => {
                for point in items {
                    position(point)?;
                }
            }
            Components::Lines(items) => {
                for path in items {
                    for point in path.as_array()? {
                        position(point)?;
                    }
                }
            }
        }
        Some(())
    })?;
    // A standalone empty MultiPolygon is accepted. A collection needs at
    // least one polygon component.
    let valid = has_polygon_type && (input["type"] != "FeatureCollection" || !polygons.is_empty());
    valid.then_some(polygons)
}

pub(crate) fn distance_geometries(input: &Json) -> Option<Vec<SimpleGeometry>> {
    let mut output = Vec::new();
    // Preserve empty components and their position. A zero distance can
    // stop evaluation before a later empty line would cause an error.
    visit(input, |parts| {
        match parts {
            Components::Points(items) => {
                for item in items {
                    output.push(SimpleGeometry::Point(position(item)?));
                }
            }
            Components::Lines(items) => {
                for item in items {
                    output.push(SimpleGeometry::LineString(line(item)?));
                }
            }
            Components::Polygons(items) => {
                for item in items {
                    output.push(SimpleGeometry::Polygon(polygon(item)?));
                }
            }
        }
        Some(())
    })?;
    Some(output)
}

impl crate::Feature {
    /// Project a GeoJSON geometry object into a Web Mercator tile. The tile stays bound
    /// to the projected coordinates and takes precedence over the evaluation context.
    /// Multi-geometries use their base tile type. Projection rounds world coordinates
    /// before subtracting the origin, without clipping or wrapping longitude.
    ///
    /// Returns `None` for unsupported types (including GeometryCollection), malformed
    /// or empty coordinates and positions outside the open latitude interval (-90, 90).
    /// This does not validate topology or ring winding. As in tile input, multipart
    /// lines are flattened for distance evaluation.
    ///
    /// ```
    /// use ml_style_vm::{CanonicalTileId, EvalContext, Feature, compile_expression};
    /// use serde_json::json;
    /// let tile = CanonicalTileId { z: 1, x: 1, y: 1 };
    /// let point = json!({"type": "Point", "coordinates": [90, 0]});
    /// let feature = Feature::default().with_geojson_geometry(&point, tile).unwrap();
    /// let ctx = EvalContext::new(&feature);
    /// let distance = compile_expression(&json!(["distance", point]), &json!({"type":"number"}), None).unwrap();
    /// assert_eq!(distance.evaluate(&ctx).as_f64(), Some(0.0));
    /// ```
    pub fn with_geojson_geometry(self, geometry: &Json, tile: crate::CanonicalTileId) -> Option<Self> {
        let world = math::powi(2.0, i32::from(tile.z)) * super::EXTENT;
        let origin = [f64::from(tile.x) * super::EXTENT, f64::from(tile.y) * super::EXTENT];
        let project = |input: &Json| {
            let p = position(input)?;
            if p[1].abs() >= 90.0 {
                return None;
            }
            let [x, y] = super::tile_coordinates(p, world);
            (x.is_finite() && y.is_finite()).then_some([x - origin[0], y - origin[1]])
        };
        let path = |input: &Json| input.as_array()?.iter().map(project).collect::<Option<Vec<_>>>();
        let (kind, parts) = match components(geometry)? {
            Components::Points(items) => (
                GeometryType::Point,
                items.iter().map(|point| Some(vec![project(point)?])).collect::<Option<Vec<_>>>()?,
            ),
            Components::Lines(items) => (GeometryType::LineString, items.iter().map(path).collect::<Option<Vec<_>>>()?),
            Components::Polygons(items) => {
                let mut parts = Vec::new();
                for polygon in items {
                    let rings = polygon.as_array()?;
                    if rings.is_empty() {
                        return None;
                    }
                    for ring in rings {
                        parts.push(path(ring)?);
                    }
                }
                (GeometryType::Polygon, parts)
            }
        };
        if parts.is_empty() || parts.iter().any(Vec::is_empty) {
            return None;
        }
        Some(self.with_geometry_type(kind).with_projected_geometry(parts, tile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn within_validates_coordinates_even_for_ignored_features() {
        let mut collection = json!({"type": "FeatureCollection", "features": [
            {"type": "Feature", "geometry": null},
            {"type": "Feature", "geometry": {"type": "LineString", "coordinates": [[0, 1, 2]]}},
            {"type": "Feature", "geometry": {"type": "Polygon", "coordinates": [[[0,0],[1,0],[0,1],[0,0]]]}}
        ]});
        assert_eq!(within_polygons(&collection).unwrap().len(), 1);
        assert_eq!(distance_geometries(&collection).unwrap().len(), 2);

        collection["features"][1]["geometry"]["coordinates"][0][2] = Json::Null;
        assert!(within_polygons(&collection).is_none());
        assert!(distance_geometries(&collection).is_none());
    }

    #[test]
    fn empty_multipolygon_and_empty_collection_have_distinct_within_rules() {
        let empty = json!({"type": "MultiPolygon", "coordinates": []});
        assert!(within_polygons(&empty).unwrap().is_empty());
        let collection = json!({"type": "FeatureCollection", "features": [
            {"type": "Feature", "geometry": empty}
        ]});
        assert!(within_polygons(&collection).is_none());
        assert!(distance_geometries(&collection).unwrap().is_empty());
    }
}
