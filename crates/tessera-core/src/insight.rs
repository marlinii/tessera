//! The "you" dashboard (spec §10.6): the library read back to its owner as a
//! life in numbers — photos a month, the places most returned to, the
//! cameras and phones carried, and where the owner has been.
//!
//! Counts only, over active photos outside a locked vault. Nothing here
//! leaves the owner's machine; it is a screen, not a share.

use serde::Serialize;

use crate::error::Result;
use crate::model::Timestamp;

/// Everything the dashboard draws, in one read.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct YouStats {
    /// Photos counted.
    pub photos: u64,
    /// Photos with a capture time.
    pub dated: u64,
    /// Photos with a place.
    pub placed: u64,
    /// The earliest capture.
    pub first: Option<Timestamp>,
    /// The latest capture.
    pub last: Option<Timestamp>,
    /// Photos per capture month, oldest first; months with none are left out.
    pub months: Vec<MonthCount>,
    /// The places most returned to: most distinct days first.
    pub places: Vec<PlaceCount>,
    /// Countries photographed in, most photos first.
    pub countries: Vec<CountryCount>,
    /// The cameras and phones that took the photos, most photos first.
    pub devices: Vec<DeviceCount>,
    /// Where photos were taken, binned to a quarter degree.
    pub travel: Vec<GeoBin>,
}

/// Photos in one capture month.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct MonthCount {
    /// `YYYY-MM` (UTC).
    pub month: String,
    /// Photos that month.
    pub photos: u64,
}

/// A place and how often the owner was there.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct PlaceCount {
    /// The town or city.
    pub place: String,
    /// Its state or region, when known.
    pub admin_area: Option<String>,
    /// Its country, when known.
    pub country: Option<String>,
    /// Photos taken there.
    pub photos: u64,
    /// Distinct capture days there — visits, roughly.
    pub days: u64,
    /// The first photo there.
    pub first: Option<Timestamp>,
    /// The latest photo there.
    pub last: Option<Timestamp>,
    /// Where its photos were taken, on average, when they say.
    pub lat: Option<f64>,
    /// See `lat`.
    pub lon: Option<f64>,
}

/// A country and the photos taken in it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CountryCount {
    /// The country.
    pub country: String,
    /// Photos taken there.
    pub photos: u64,
}

/// One camera or phone.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct DeviceCount {
    /// Its maker, as the file says.
    pub make: Option<String>,
    /// What to call it: the model, with the maker in front when the model
    /// does not already say it ("Canon EOS R5", "Apple iPhone 13").
    pub name: String,
    /// Photos it took.
    pub photos: u64,
    /// Its first dated photo.
    pub first: Option<Timestamp>,
    /// Its latest dated photo.
    pub last: Option<Timestamp>,
}

/// Photos taken in one quarter-degree cell.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct GeoBin {
    /// The cell's centre latitude.
    pub lat: f64,
    /// The cell's centre longitude.
    pub lon: f64,
    /// Photos in it.
    pub photos: u64,
}

/// Reads the library as the dashboard needs it.
pub trait InsightStore {
    /// The dashboard, with at most `top` places and devices.
    fn you_stats(&self, top: usize) -> Result<YouStats>;
}
