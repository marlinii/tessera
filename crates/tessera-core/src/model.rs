//! Core domain model — the INDEX layer entities of the master spec (§7.1).

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::hash::{ContentHash, Phash};

/// A Unix timestamp in milliseconds.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct Timestamp(pub i64);

impl Timestamp {
    /// The current wall-clock time.
    pub fn now() -> Self {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Timestamp(ms)
    }

    /// The value in milliseconds since the Unix epoch.
    pub fn as_millis(self) -> i64 {
        self.0
    }

    /// The calendar date in UTC: year, month (1–12), day (1–31). Capture
    /// times are the camera's wall clock stored as if UTC, so for a photo
    /// this is the date where it was taken.
    pub fn civil(self) -> (i64, u32, u32) {
        // Civil from days (Howard Hinnant) — no date library needed.
        let z = self.0.div_euclid(86_400_000) + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    /// Midnight UTC at the start of a calendar date; `None` for a month or
    /// day out of range (a day past the month's end rolls over).
    pub fn from_civil(year: i64, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let (m, d) = (i64::from(month), i64::from(day));
        let y = if m <= 2 { year - 1 } else { year };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(Timestamp((era * 146_097 + doe - 719_468) * 86_400_000))
    }
}

#[cfg(test)]
mod civil_tests {
    use super::Timestamp;

    #[test]
    fn dates_round_trip() {
        assert_eq!(Timestamp(0).civil(), (1970, 1, 1));
        assert_eq!(Timestamp(1_714_521_600_000).civil(), (2024, 5, 1));
        assert_eq!(Timestamp(-1).civil(), (1969, 12, 31));
        for (y, m, d) in [(2024, 2, 29), (2000, 3, 1), (1999, 12, 31), (2026, 10, 14)] {
            let t = Timestamp::from_civil(y, m, d).unwrap();
            assert_eq!(t.civil(), (y, m, d));
            assert_eq!(Timestamp(t.0 + 86_399_999).civil(), (y, m, d));
        }
        assert_eq!(Timestamp::from_civil(2024, 13, 1), None);
    }
}

macro_rules! int_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
        pub struct $name(pub i64);

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

int_id!(
    /// Row identity of a photo.
    PhotoId
);
int_id!(
    /// Row identity of an album.
    AlbumId
);
int_id!(
    /// Row identity of a vault (spec §9.1).
    VaultId
);

/// Stable identity of a device, derived from its public key.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct DeviceId(pub String);

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Privacy tier. `Sensitive` is excluded from shares by default; `Vaulted` from
/// everything (spec §9.1, Design Law 6). Auto-tiering happens in Pass 2.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SensitivityTier {
    /// Broadly shareable.
    PublicIsh,
    /// Default tier for ordinary photos.
    #[default]
    Personal,
    /// Documents, IDs, medical, conversation screenshots — never shared by default.
    Sensitive,
    /// Manually vaulted — excluded from everything.
    Vaulted,
}

impl SensitivityTier {
    /// The stable string form stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PublicIsh => "public-ish",
            Self::Personal => "personal",
            Self::Sensitive => "sensitive",
            Self::Vaulted => "vaulted",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "public-ish" => Self::PublicIsh,
            "personal" => Self::Personal,
            "sensitive" => Self::Sensitive,
            "vaulted" => Self::Vaulted,
            other => {
                return Err(Error::InvalidData(format!(
                    "unknown sensitivity tier: {other}"
                )))
            }
        })
    }
}

/// Lifecycle state of a photo row.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhotoStatus {
    /// Present and indexed.
    #[default]
    Active,
    /// Soft-deleted by the user.
    Trashed,
    /// The source file is no longer where it was imported from.
    Missing,
}

impl PhotoStatus {
    /// The stable string form stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Trashed => "trashed",
            Self::Missing => "missing",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "active" => Self::Active,
            "trashed" => Self::Trashed,
            "missing" => Self::Missing,
            other => return Err(Error::InvalidData(format!("unknown photo status: {other}"))),
        })
    }
}

/// How an album's membership is determined.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlbumKind {
    /// Explicit, user-curated membership.
    #[default]
    Manual,
    /// Rule-based (a saved query).
    Smart,
    /// Backed by a shared collection (Phase 4).
    Shared,
}

impl AlbumKind {
    /// The stable string form stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Smart => "smart",
            Self::Shared => "shared",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "manual" => Self::Manual,
            "smart" => Self::Smart,
            "shared" => Self::Shared,
            other => return Err(Error::InvalidData(format!("unknown album kind: {other}"))),
        })
    }
}

/// A single EXIF key/value pair (exploded and indexed, per spec §7.1).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ExifEntry {
    /// The EXIF tag name.
    pub key: String,
    /// The tag's stringified value.
    pub value: String,
}

impl ExifEntry {
    /// Construct an entry from any string-like key and value.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// A photo's reverse-geocoded location (offline; no network — spec §5.1).
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Location {
    /// Latitude in decimal degrees.
    pub lat: Option<f64>,
    /// Longitude in decimal degrees.
    pub lon: Option<f64>,
    /// Altitude in meters.
    pub alt: Option<f64>,
    /// Geohash of the coordinate.
    pub geohash: Option<String>,
    /// Human-readable place name.
    pub place_name: Option<String>,
    /// Administrative area (state/region).
    pub admin_area: Option<String>,
    /// Country name.
    pub country: Option<String>,
    /// What named this place, when something did.
    pub place_source: Option<PlaceSource>,
}

/// What named the place a photo was taken.
///
/// The two sources are good in different situations, so which one answered is
/// worth keeping: the bundled dataset knows cities of 15,000 and up and will
/// not guess beyond 50 km, while a capture app's stamp names the village it
/// was standing in — and got it from a device that had the real thing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceSource {
    /// The bundled reverse geocoder, from the photo's coordinates.
    Geocoder,
    /// Read off the face of the photo itself.
    Photo,
}

impl PlaceSource {
    /// The stored spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            PlaceSource::Geocoder => "geocoder",
            PlaceSource::Photo => "photo",
        }
    }

    /// Parse the stored spelling; anything else is no source at all.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "geocoder" => Some(PlaceSource::Geocoder),
            "photo" => Some(PlaceSource::Photo),
            _ => None,
        }
    }
}

/// A fully materialized photo row.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Photo {
    /// Row identity.
    pub id: PhotoId,
    /// BLAKE3 content hash (exact-dedup identity).
    pub content_hash: ContentHash,
    /// Perceptual hash, if computed.
    pub phash: Option<Phash>,
    /// Absolute path to the source file (never modified).
    pub file_path: String,
    /// Capture time, if known.
    pub taken_at: Option<Timestamp>,
    /// When the photo was imported into the library.
    pub imported_at: Timestamp,
    /// Pixel width, if known.
    pub width: Option<u32>,
    /// Pixel height, if known.
    pub height: Option<u32>,
    /// MIME type.
    pub mime: String,
    /// Originating device, if known.
    pub device_id: Option<DeviceId>,
    /// Groups the frames of a Live Photo / burst.
    pub live_photo_pair_id: Option<String>,
    /// Privacy tier.
    pub sensitivity_tier: SensitivityTier,
    /// The vault this photo is in, if the owner has put it away.
    ///
    /// Being in a vault is not the same as being hidden: a vault the owner
    /// has unlocked shows its photos like any others. See
    /// [`crate::VaultStore::can_see`], which is where that question is
    /// answered — and should be the only place it is.
    pub vault: Option<VaultId>,
    /// Lifecycle status.
    pub status: PhotoStatus,
    /// Technical quality measured at ingest (spec §6 Pass 1), when the file
    /// could be decoded.
    pub quality: Option<crate::quality::Quality>,
}

impl Photo {
    /// Whether this photo is in a vault at all.
    ///
    /// Not the same question as whether it can be seen: that one depends on
    /// whether the vault is open, and only the store knows.
    pub fn is_vaulted(&self) -> bool {
        self.vault.is_some()
    }

    /// Where this photo sits on the timeline.
    ///
    /// When it was taken, if that is known; otherwise when it arrived. A photo
    /// whose EXIF was stripped — a scan, a screenshot, a download, anything
    /// that came through a chat app — is still the owner's photo, and a
    /// timeline that quietly omits it is lying about what the library holds.
    pub fn sort_key(&self) -> Timestamp {
        self.taken_at.unwrap_or(self.imported_at)
    }
}

/// Fields required to insert a new photo. `imported_at` defaults to now when `None`.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct NewPhoto {
    /// BLAKE3 content hash (required).
    pub content_hash: ContentHash,
    /// Perceptual hash, if already computed.
    pub phash: Option<Phash>,
    /// Absolute path to the source file.
    pub file_path: String,
    /// Capture time, if known.
    pub taken_at: Option<Timestamp>,
    /// Import time; defaults to now if `None`.
    pub imported_at: Option<Timestamp>,
    /// Pixel width, if known.
    pub width: Option<u32>,
    /// Pixel height, if known.
    pub height: Option<u32>,
    /// MIME type.
    pub mime: String,
    /// Originating device, if known.
    pub device_id: Option<DeviceId>,
    /// Live Photo / burst group id.
    pub live_photo_pair_id: Option<String>,
    /// Privacy tier (defaults to `Personal`).
    pub sensitivity_tier: SensitivityTier,
    /// The vault to import straight into, if any.
    pub vault: Option<VaultId>,
    /// Quality measured at ingest, if the file could be decoded.
    pub quality: Option<crate::quality::Quality>,
}

impl NewPhoto {
    /// Minimal constructor: content hash, path, and MIME type; everything else defaulted.
    pub fn new(
        content_hash: ContentHash,
        file_path: impl Into<String>,
        mime: impl Into<String>,
    ) -> Self {
        Self {
            content_hash,
            file_path: file_path.into(),
            mime: mime.into(),
            ..Default::default()
        }
    }
}

/// A materialized album row.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Album {
    /// Row identity.
    pub id: AlbumId,
    /// Display name.
    pub name: String,
    /// Membership kind.
    pub kind: AlbumKind,
    /// Rule JSON for smart albums.
    pub rule_json: Option<String>,
    /// Owning identity (for shared albums).
    pub owner_identity: Option<String>,
}

/// Fields required to create an album.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct NewAlbum {
    /// Display name.
    pub name: String,
    /// Membership kind (defaults to `Manual`).
    pub kind: AlbumKind,
    /// Rule JSON for smart albums.
    pub rule_json: Option<String>,
    /// Owning identity (for shared albums).
    pub owner_identity: Option<String>,
}

impl NewAlbum {
    /// A manual album with the given name.
    pub fn manual(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: AlbumKind::Manual,
            ..Default::default()
        }
    }
}

/// A trusted device (this hub or a paired phone) — spec §7.1.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Device {
    /// Stable identity.
    pub id: DeviceId,
    /// Human-friendly name.
    pub name: String,
    /// Ed25519 public key bytes, if known.
    pub pubkey: Option<Vec<u8>>,
    /// Device kind (e.g. `"hub"`, `"phone"`).
    pub kind: Option<String>,
    /// Last time the device was seen.
    pub last_seen: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_str_roundtrip() {
        for t in [
            SensitivityTier::PublicIsh,
            SensitivityTier::Personal,
            SensitivityTier::Sensitive,
            SensitivityTier::Vaulted,
        ] {
            assert_eq!(SensitivityTier::parse(t.as_str()).unwrap(), t);
        }
        assert!(SensitivityTier::parse("nope").is_err());
        assert_eq!(SensitivityTier::default(), SensitivityTier::Personal);
    }

    #[test]
    fn new_photo_has_sane_defaults() {
        let p = NewPhoto::new(ContentHash::default(), "/x.jpg", "image/jpeg");
        assert_eq!(p.sensitivity_tier, SensitivityTier::Personal);
        assert!(p.vault.is_none());
        assert!(p.taken_at.is_none());
        assert!(p.imported_at.is_none());
    }
}
