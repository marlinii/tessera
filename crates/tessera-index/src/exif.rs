//! EXIF extraction: capture time, GPS location, and a flat record of every tag.
//!
//! Uses the `kamadak-exif` crate (imported as `kexif`). Extraction is best-effort:
//! images without EXIF, or with malformed EXIF, yield [`ExifData::default`].

use std::io::Cursor;

use kexif::{In, Tag, Value};
use tessera_core::{ExifEntry, Location, Timestamp};

/// Structured EXIF facts extracted from an image container.
#[derive(Clone, Debug, Default)]
pub struct ExifData {
    /// Capture time (from `DateTimeOriginal`, falling back to `DateTime`), treated as UTC.
    pub taken_at: Option<Timestamp>,
    /// GPS location, if both latitude and longitude are present.
    pub location: Option<Location>,
    /// Every primary-IFD tag as a `key = value` pair, indexed for search.
    pub entries: Vec<ExifEntry>,
}

/// Parse EXIF from an image container's bytes. Never errors — returns defaults when
/// there is no readable EXIF.
pub fn read_exif(bytes: &[u8]) -> ExifData {
    let mut cursor = Cursor::new(bytes);
    let exif = match kexif::Reader::new().read_from_container(&mut cursor) {
        Ok(e) => e,
        Err(_) => return ExifData::default(),
    };

    let mut data = ExifData::default();
    for field in exif.fields() {
        if field.ifd_num == In::PRIMARY {
            let value = field.display_value().with_unit(&exif).to_string();
            data.entries
                .push(ExifEntry::new(field.tag.to_string(), value));
        }
    }

    data.taken_at = exif
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::DateTime, In::PRIMARY))
        .and_then(ascii_value)
        .and_then(|s| parse_exif_datetime(&s));

    data.location = read_gps(&exif);
    data
}

/// The first ASCII string value of a field, if it is ASCII-typed.
fn ascii_value(field: &kexif::Field) -> Option<String> {
    match &field.value {
        Value::Ascii(vs) => vs
            .first()
            .map(|b| String::from_utf8_lossy(b).trim().to_string()),
        _ => None,
    }
}

/// Parse the fixed EXIF datetime format `YYYY:MM:DD HH:MM:SS` (no timezone → UTC).
fn parse_exif_datetime(s: &str) -> Option<Timestamp> {
    let (date, clock) = s.trim().split_once(' ')?;
    let mut d = date.split(':');
    let year: i32 = d.next()?.parse().ok()?;
    let month: u8 = d.next()?.parse().ok()?;
    let day: u8 = d.next()?.parse().ok()?;
    let mut t = clock.split(':');
    let hour: u8 = t.next()?.parse().ok()?;
    let minute: u8 = t.next()?.parse().ok()?;
    let second: u8 = t.next()?.parse().ok()?;

    let date =
        time::Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()?;
    let clock = time::Time::from_hms(hour, minute, second).ok()?;
    let dt = time::PrimitiveDateTime::new(date, clock);
    Some(Timestamp(dt.assume_utc().unix_timestamp() * 1000))
}

/// Read GPS latitude and longitude, applying the N/S and E/W reference signs.
fn read_gps(exif: &kexif::Exif) -> Option<Location> {
    let lat = gps_coord(exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, b'S')?;
    let lon = gps_coord(exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, b'W')?;
    Some(Location {
        lat: Some(lat),
        lon: Some(lon),
        ..Default::default()
    })
}

/// Convert a degrees/minutes/seconds GPS coordinate to signed decimal degrees.
fn gps_coord(exif: &kexif::Exif, coord: Tag, reference: Tag, negative_ref: u8) -> Option<f64> {
    let field = exif.get_field(coord, In::PRIMARY)?;
    let dms = match &field.value {
        Value::Rational(v) if v.len() >= 3 => v,
        _ => return None,
    };
    let mut value = dms[0].to_f64() + dms[1].to_f64() / 60.0 + dms[2].to_f64() / 3600.0;

    if let Some(field) = exif.get_field(reference, In::PRIMARY) {
        if let Value::Ascii(a) = &field.value {
            if a.first().and_then(|s| s.first()).copied() == Some(negative_ref) {
                value = -value;
            }
        }
    }
    Some(value)
}
