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

    /// The nearest known place to a coordinate, and how far away it is.
    pub fn nearest(&self, lat: f64, lon: f64) -> Option<(&Place, f64)> {
        self.places
            .iter()
            .map(|p| (p, haversine_km(lat, lon, p.lat, p.lon)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Fill `geohash` and (from the nearest place) `place_name`/`admin_area`/`country`
    /// for a location that already carries `lat`/`lon`. A no-op without coordinates.
    pub fn enrich(&self, location: &mut Location) {
        let (Some(lat), Some(lon)) = (location.lat, location.lon) else {
            return;
        };
        location.geohash = Some(geohash(lat, lon, 9));
        // Only name a place the photo could plausibly have been taken in. The
        // nearest entry in a finite list is always *some* city; without this,
        // a photo from a town the dataset has never heard of is confidently
        // labelled with one hundreds of kilometres away — and that name then
        // becomes a place in the brain, a trip in the timeline, and something
        // an agent tells the owner. No name is a gap; a wrong name is a lie.
        if let Some((place, distance_km)) = self.nearest(lat, lon) {
            if distance_km <= MAX_PLACE_DISTANCE_KM {
                location.place_name = Some(place.name.clone());
                location.admin_area = Some(place.admin.clone());
                location.country = Some(place.country.clone());
                location.place_source = Some(tessera_core::PlaceSource::Geocoder);
            }
        }
    }
}

/// How far a photo may be from a known city and still be said to be there.
///
/// The bundled dataset lists cities of 15,000 people or more, so in rural
/// areas the nearest entry is genuinely tens of kilometres off — that is a
/// photo near a town, not in it. Beyond this, the coordinates are kept and the
/// name is left empty.
const MAX_PLACE_DISTANCE_KM: f64 = 50.0;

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
        assert_eq!(
            g.nearest(34.0195, -118.4912).unwrap().0.name,
            "Santa Monica"
        );
        // A dense dataset names the nearest *centre*, which in a big city is
        // a district rather than the city — right, and worth knowing.
        let (place, distance) = g.nearest(40.71, -74.01).unwrap();
        assert_eq!(place.admin, "New York");
        assert!(distance < 5.0, "{distance} km from downtown New York");
    }

    #[test]
    fn geohash_matches_reference_point() {
        // The classic reference coordinate encodes to "u4pruydqqvj".
        assert!(geohash(57.64911, 10.40744, 11).starts_with("u4pru"));
    }

    #[test]
    fn a_place_far_from_any_known_city_is_left_unnamed() {
        let g = ReverseGeocoder::bundled();
        // The middle of the South Atlantic. The nearest city in any finite
        // list is thousands of kilometres away, and naming it would be a lie.
        let mut middle_of_nowhere = Location {
            lat: Some(-35.0),
            lon: Some(-20.0),
            ..Location::default()
        };
        g.enrich(&mut middle_of_nowhere);
        assert!(middle_of_nowhere.geohash.is_some(), "coordinates are kept");
        assert!(
            middle_of_nowhere.place_name.is_none(),
            "got {:?}",
            middle_of_nowhere.place_name
        );
    }

    #[test]
    fn a_real_photo_location_is_named_correctly() {
        // From the field library this was tested against: a utility pole on
        // Buddie Avenue in St. Louis County, Missouri. The old 53-city dataset
        // called it Springfield, Illinois — 150 km away, and confidently.
        let g = ReverseGeocoder::bundled();
        let (place, distance) = g.nearest(38.768438, -90.324278).unwrap();
        assert_eq!(place.admin, "Missouri");
        assert_eq!(place.country, "United States");
        assert!(distance < 5.0, "{} is {distance} km away", place.name);
        // Nearest *centre*, not the municipality the address belongs to: this
        // returns neighbouring Florissant rather than Ferguson. A photo is
        // said to be near a place, which is all a centroid can honestly say.
        assert!(
            ["Florissant", "Ferguson"].contains(&place.name.as_str()),
            "unexpected place: {}",
            place.name
        );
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
