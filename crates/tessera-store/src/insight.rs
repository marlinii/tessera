//! SQLite implementation of [`InsightStore`]: the "you" dashboard (§10.6).

use std::collections::HashMap;

use rusqlite::Connection;
use tessera_core::{
    CountryCount, DeviceCount, Error, GeoBin, InsightStore, MonthCount, PlaceCount, Result,
    Timestamp, YouStats,
};

use crate::sqlite::SqliteStore;

fn rows<T>(
    conn: &Connection,
    sql: &str,
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut stmt = conn.prepare(sql).map_err(Error::storage)?;
    let mapped = stmt.query_map([], map).map_err(Error::storage)?;
    mapped
        .collect::<rusqlite::Result<_>>()
        .map_err(Error::storage)
}

/// An EXIF string as the reader prints it (`"Canon"`, sometimes padded or
/// with an empty second value), cleaned into a name a person would write.
fn clean(raw: &str) -> String {
    let s: String = raw.chars().filter(|c| *c != '"').collect();
    s.trim().trim_end_matches(',').trim().to_string()
}

/// A device's name: the model, with the maker in front unless the model
/// already starts with it.
fn device_name(make: Option<&str>, model: &str) -> String {
    match make {
        Some(make)
            if !make.is_empty() && !model.to_lowercase().starts_with(&make.to_lowercase()) =>
        {
            // "NIKON CORPORATION" makes "NIKON D750"; the corporation is noise.
            let short = make.split_whitespace().next().unwrap_or(make);
            if model.to_lowercase().starts_with(&short.to_lowercase()) {
                model.to_string()
            } else {
                format!("{short} {model}")
            }
        }
        _ => model.to_string(),
    }
}

impl InsightStore for SqliteStore {
    fn you_stats(&self, top: usize) -> Result<YouStats> {
        let visible = self.visible("p");
        let only = format!("p.status = 'active' AND {visible}");
        let top = top.max(1);
        let conn = self.lock();

        let (photos, dated, first, last) = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*), COUNT(p.taken_at), MIN(p.taken_at), MAX(p.taken_at)
                     FROM photo p WHERE {only}"
                ),
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, Option<i64>>(2)?.map(Timestamp),
                        r.get::<_, Option<i64>>(3)?.map(Timestamp),
                    ))
                },
            )
            .map_err(Error::storage)?;
        let placed: u64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM photo p JOIN location l ON l.photo_id = p.id
                     WHERE {only} AND (l.place_name IS NOT NULL OR l.lat IS NOT NULL)"
                ),
                [],
                |r| r.get::<_, i64>(0),
            )
            .map_err(Error::storage)? as u64;

        let months = rows(
            &conn,
            &format!(
                "SELECT strftime('%Y-%m', p.taken_at / 1000, 'unixepoch'), COUNT(*)
                 FROM photo p WHERE {only} AND p.taken_at IS NOT NULL
                 GROUP BY 1 ORDER BY 1"
            ),
            |r| {
                Ok(MonthCount {
                    month: r.get(0)?,
                    photos: r.get::<_, i64>(1)? as u64,
                })
            },
        )?;

        let places = rows(
            &conn,
            &format!(
                "SELECT l.place_name, l.admin_area, l.country, COUNT(*),
                        COUNT(DISTINCT date(p.taken_at / 1000, 'unixepoch')),
                        MIN(p.taken_at), MAX(p.taken_at), AVG(l.lat), AVG(l.lon)
                 FROM photo p JOIN location l ON l.photo_id = p.id
                 WHERE {only} AND l.place_name IS NOT NULL
                 GROUP BY 1, 2, 3
                 ORDER BY 5 DESC, 4 DESC, 1
                 LIMIT {top}"
            ),
            |r| {
                Ok(PlaceCount {
                    place: r.get(0)?,
                    admin_area: r.get(1)?,
                    country: r.get(2)?,
                    photos: r.get::<_, i64>(3)? as u64,
                    days: r.get::<_, i64>(4)? as u64,
                    first: r.get::<_, Option<i64>>(5)?.map(Timestamp),
                    last: r.get::<_, Option<i64>>(6)?.map(Timestamp),
                    lat: r.get(7)?,
                    lon: r.get(8)?,
                })
            },
        )?;

        let countries = rows(
            &conn,
            &format!(
                "SELECT l.country, COUNT(*)
                 FROM photo p JOIN location l ON l.photo_id = p.id
                 WHERE {only} AND l.country IS NOT NULL
                 GROUP BY 1 ORDER BY 2 DESC, 1"
            ),
            |r| {
                Ok(CountryCount {
                    country: r.get(0)?,
                    photos: r.get::<_, i64>(1)? as u64,
                })
            },
        )?;

        // Grouped on the raw strings, then merged once they are cleaned:
        // the same camera is written `"iPhone 13"` and `iPhone 13 ` by
        // different apps.
        let raw = rows(
            &conn,
            &format!(
                "SELECT mk.value, md.value, COUNT(*), MIN(p.taken_at), MAX(p.taken_at)
                 FROM photo p
                 JOIN exif md ON md.photo_id = p.id AND md.key = 'Model'
                 LEFT JOIN exif mk ON mk.photo_id = p.id AND mk.key = 'Make'
                 WHERE {only}
                 GROUP BY 1, 2"
            ),
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            },
        )?;
        let mut devices: HashMap<String, DeviceCount> = HashMap::new();
        for (make, model, n, lo, hi) in raw {
            let make = make.map(|m| clean(&m)).filter(|m| !m.is_empty());
            let model = clean(&model);
            if model.is_empty() {
                continue;
            }
            let name = device_name(make.as_deref(), &model);
            let d = devices.entry(name.to_lowercase()).or_insert(DeviceCount {
                make: make.clone(),
                name,
                photos: 0,
                first: None,
                last: None,
            });
            d.photos += n;
            let lo = lo.map(Timestamp);
            let hi = hi.map(Timestamp);
            d.first = match (d.first, lo) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            d.last = d.last.max(hi);
        }
        let mut devices: Vec<DeviceCount> = devices.into_values().collect();
        devices.sort_by(|a, b| b.photos.cmp(&a.photos).then(a.name.cmp(&b.name)));
        devices.truncate(top);

        let travel = rows(
            &conn,
            &format!(
                "SELECT ROUND(l.lat * 4) / 4.0, ROUND(l.lon * 4) / 4.0, COUNT(*)
                 FROM photo p JOIN location l ON l.photo_id = p.id
                 WHERE {only} AND l.lat IS NOT NULL AND l.lon IS NOT NULL
                 GROUP BY 1, 2 ORDER BY 3 DESC"
            ),
            |r| {
                Ok(GeoBin {
                    lat: r.get(0)?,
                    lon: r.get(1)?,
                    photos: r.get::<_, i64>(2)? as u64,
                })
            },
        )?;

        Ok(YouStats {
            photos,
            dated,
            placed,
            first,
            last,
            months,
            places,
            countries,
            devices,
            travel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_strings_become_names() {
        assert_eq!(clean("\"Canon\""), "Canon");
        assert_eq!(clean("\"iPhone 13\", \"\""), "iPhone 13");
        assert_eq!(device_name(Some("Apple"), "iPhone 13"), "Apple iPhone 13");
        assert_eq!(device_name(Some("Canon"), "Canon EOS R5"), "Canon EOS R5");
        assert_eq!(
            device_name(Some("NIKON CORPORATION"), "NIKON D750"),
            "NIKON D750"
        );
        assert_eq!(device_name(None, "Pixel 7"), "Pixel 7");
    }
}
