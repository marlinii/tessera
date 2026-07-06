//! Offline reverse geocoding: map a GPS coordinate to the nearest known place,
//! plus base-32 geohash encoding.
//!
//! Ships with a small bundled cities dataset; drop in a larger GeoNames export
//! (same TSV columns) for wider coverage. Lookup is a linear nearest-neighbor
//! scan — fine for the bundled set; a spatial index is a later performance concern.

use tessera_core::Location;

/// A populated place with a representative coordinate.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// Place name (e.g. `"Santa Monica"`).
    pub name: String,
    /// Administrative area (state/region).
    pub admin: String,
    /// Country name.
    pub country: String,
    /// Latitude in decimal degrees.
    pub lat: f64,
    /// Longitude in decimal degrees.
    pub lon: f64,
}

/// The bundled starter dataset (`name<TAB>admin<TAB>country<TAB>lat<TAB>lon`).
const CITIES_TSV: &str = include_str!("../data/cities.tsv");

/// A nearest-neighbor reverse geocoder over an in-memory list of places.
#[derive(Clone, Debug, Default)]
pub struct ReverseGeocoder {
    places: Vec<Place>,
}

impl ReverseGeocoder {
    /// Build from the bundled cities dataset.
    pub fn bundled() -> Self {
        Self::from_tsv(CITIES_TSV)
    }

    /// Build from a TSV string with columns `name, admin, country, lat, lon`.
    /// Blank lines and lines starting with `#` are ignored; malformed rows are skipped.
    pub fn from_tsv(tsv: &str) -> Self {
        let mut places = Vec::new();
        for line in tsv.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut f = line.split('\t');
            let (Some(name), Some(admin), Some(country), Some(lat), Some(lon)) =
                (f.next(), f.next(), f.next(), f.next(), f.next())
            else {
                continue;
            };
            if let (Ok(lat), Ok(lon)) = (lat.trim().parse(), lon.trim().parse()) {
                places.push(Place {
                    name: name.trim().to_string(),
                    admin: admin.trim().to_string(),
                    country: country.trim().to_string(),
                    lat,
                    lon,
                });
            }
        }
        Self { places }
    }

    /// Number of known places.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Whether the dataset is empty.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The nearest known place to a coordinate, by great-circle distance.
    pub fn nearest(&self, lat: f64, lon: f64) -> Option<&Place> {
        self.places.iter().min_by(|a, b| {
            haversine_km(lat, lon, a.lat, a.lon).total_cmp(&haversine_km(lat, lon, b.lat, b.lon))
        })
    }

    /// Fill `geohash` and (from the nearest place) `place_name`/`admin_area`/`country`
    /// for a location that already carries `lat`/`lon`. A no-op without coordinates.
    pub fn enrich(&self, location: &mut Location) {
        let (Some(lat), Some(lon)) = (location.lat, location.lon) else {
            return;
        };
        location.geohash = Some(geohash(lat, lon, 9));
        if let Some(p) = self.nearest(lat, lon) {
            location.place_name = Some(p.name.clone());
            location.admin_area = Some(p.admin.clone());
            location.country = Some(p.country.clone());
        }
    }
}

/// Great-circle distance between two coordinates, in kilometers.
fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    const EARTH_RADIUS_KM: f64 = 6371.0;
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_KM * a.sqrt().asin()
}

/// Standard base-32 geohash encoding of a coordinate to `len` characters.
pub fn geohash(lat: f64, lon: f64, len: usize) -> String {
    const BASE32: &[u8; 32] = b"0123456789bcdefghjkmnpqrstuvwxyz";
    let mut lat_range = (-90.0f64, 90.0f64);
    let mut lon_range = (-180.0f64, 180.0f64);
    let mut hash = String::with_capacity(len);
    let mut bits = 0u8;
    let mut bit_count = 0u8;
    let mut even = true;
    while hash.len() < len {
        if even {
            let mid = (lon_range.0 + lon_range.1) / 2.0;
            if lon >= mid {
                bits = (bits << 1) | 1;
                lon_range.0 = mid;
            } else {
                bits <<= 1;
                lon_range.1 = mid;
            }
        } else {
            let mid = (lat_range.0 + lat_range.1) / 2.0;
            if lat >= mid {
                bits = (bits << 1) | 1;
                lat_range.0 = mid;
            } else {
                bits <<= 1;
                lat_range.1 = mid;
            }
        }
        even = !even;
        bit_count += 1;
        if bit_count == 5 {
            hash.push(BASE32[bits as usize] as char);
            bits = 0;
            bit_count = 0;
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nearest_city() {
        let g = ReverseGeocoder::bundled();
        assert!(!g.is_empty());
        assert_eq!(g.nearest(34.0195, -118.4912).unwrap().name, "Santa Monica");
        assert_eq!(g.nearest(40.71, -74.01).unwrap().name, "New York");
    }

    #[test]
    fn geohash_matches_reference_point() {
        // The classic reference coordinate encodes to "u4pruydqqvj".
        assert!(geohash(57.64911, 10.40744, 11).starts_with("u4pru"));
    }

    #[test]
    fn enrich_fills_place_and_geohash() {
        let g = ReverseGeocoder::bundled();
        let mut loc = Location {
            lat: Some(34.0195),
            lon: Some(-118.4912),
            ..Default::default()
        };
        g.enrich(&mut loc);
        assert_eq!(loc.place_name.as_deref(), Some("Santa Monica"));
        assert_eq!(loc.country.as_deref(), Some("United States"));
        assert!(loc.geohash.is_some());
    }
}
