//! SQLite implementation of [`AppearanceStore`]. Writing appearance facts
//! re-indexes the photo's FTS row, so color names and the screenshot/document
//! kinds are keyword-searchable immediately.

use rusqlite::{params, OptionalExtension};
use tessera_core::{
    Appearance, AppearanceStore, ColorCount, Error, Gem, KindCount, MediaKind, NewAppearance,
    PhotoId, PhotoStore, Result, Swatch, Timestamp,
};

use crate::sqlite::SqliteStore;

impl AppearanceStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_appearance(&self, pass_version: i64) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active'
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM appearance a
                   WHERE a.photo_id = p.id AND a.pass_version >= ?1
               )",
            [pass_version],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_appearance(
        &self,
        photo: PhotoId,
        pass_version: i64,
        appearance: &NewAppearance,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "INSERT OR REPLACE INTO appearance
                 (photo_id, kind, sharpness, exposure, colorfulness, aesthetic,
                  pass_version, analyzed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                photo.0,
                appearance.kind.as_str(),
                appearance.sharpness as f64,
                appearance.exposure as f64,
                appearance.colorfulness as f64,
                appearance.aesthetic as f64,
                pass_version,
                Timestamp::now().0,
            ],
        )
        .map_err(Error::storage)?;
        tx.execute("DELETE FROM photo_color WHERE photo_id = ?1", [photo.0])
            .map_err(Error::storage)?;
        for swatch in &appearance.colors {
            tx.execute(
                "INSERT OR REPLACE INTO photo_color (photo_id, name, hex, fraction)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    photo.0,
                    swatch.name.to_lowercase(),
                    swatch.hex,
                    swatch.fraction as f64
                ],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn appearance_for(&self, photo: PhotoId) -> Result<Option<Appearance>> {
        let conn = self.lock();
        let row = conn
            .query_row(
                "SELECT kind, sharpness, exposure, colorfulness, aesthetic
                 FROM appearance WHERE photo_id = ?1",
                [photo.0],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, f64>(2)?,
                        r.get::<_, f64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(Error::storage)?;
        let Some((kind, sharpness, exposure, colorfulness, aesthetic)) = row else {
            return Ok(None);
        };

        let mut stmt = conn
            .prepare(
                "SELECT name, hex, fraction FROM photo_color
                 WHERE photo_id = ?1 ORDER BY fraction DESC, name",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok(Swatch {
                    name: r.get(0)?,
                    hex: r.get(1)?,
                    fraction: r.get::<_, f64>(2)? as f32,
                })
            })
            .map_err(Error::storage)?;
        let mut colors = Vec::new();
        for r in rows {
            colors.push(r.map_err(Error::storage)?);
        }

        Ok(Some(Appearance {
            photo_id: photo,
            kind: MediaKind::parse(&kind)?,
            sharpness: sharpness as f32,
            exposure: exposure as f32,
            colorfulness: colorfulness as f32,
            aesthetic: aesthetic as f32,
            colors,
        }))
    }

    fn photos_needing_appearance(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT p.id FROM photo p
                 WHERE p.status = 'active'
                   -- A file this build cannot decode is not work, it is a
                   -- fact: leaving it in the queue means retrying it forever.
                   AND NOT EXISTS (
                       SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM appearance a
                       WHERE a.photo_id = p.id AND a.pass_version >= ?1
                   )
                 ORDER BY p.id LIMIT ?2",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![pass_version, limit as i64], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn best_photos(&self, limit: usize) -> Result<Vec<PhotoId>> {
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT a.photo_id FROM appearance a
                 JOIN photo p ON p.id = a.photo_id
                 WHERE a.kind = 'photo' AND p.status = 'active' AND {visible}
                 ORDER BY a.aesthetic DESC, a.photo_id LIMIT ?1"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn record_view(&self, photo: PhotoId, at: Timestamp) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO photo_view (photo_id, first_viewed_at, last_viewed_at, views)
             VALUES (?1, ?2, ?2, 1)
             ON CONFLICT (photo_id) DO UPDATE
             SET last_viewed_at = excluded.last_viewed_at, views = views + 1",
            params![photo.0, at.0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn forgotten_gems(&self, taken_before: Timestamp, limit: usize) -> Result<Vec<Gem>> {
        let visible = self.visible("p");
        type Row = (
            i64,
            i64,
            Option<String>,
            f64,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows: Vec<Row> = {
            let conn = self.lock();
            // The bar: the library's best quarter of photographs, by its own
            // measure — so "good" means good for this library.
            let bar: Option<f64> = conn
                .query_row(
                    "SELECT aesthetic FROM appearance WHERE kind = 'photo'
                     ORDER BY aesthetic DESC LIMIT 1
                     OFFSET (SELECT COUNT(*) / 4 FROM appearance WHERE kind = 'photo')",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(Error::storage)?;
            let Some(bar) = bar else {
                return Ok(Vec::new());
            };
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT p.id, p.taken_at, p.live_photo_pair_id, a.aesthetic,
                            (SELECT e.kind FROM event e
                             WHERE p.taken_at BETWEEN e.time_start AND e.time_end
                             ORDER BY e.time_start LIMIT 1),
                            (SELECT e.title FROM event e
                             WHERE p.taken_at BETWEEN e.time_start AND e.time_end
                             ORDER BY e.time_start LIMIT 1),
                            (SELECT group_concat(c.text, ' ') FROM caption c
                             WHERE c.photo_id = p.id AND c.model NOT LIKE 'mock%')
                     FROM photo p
                     JOIN appearance a ON a.photo_id = p.id
                     LEFT JOIN photo_view v ON v.photo_id = p.id
                     WHERE a.kind = 'photo' AND a.aesthetic >= ?1
                       AND p.status = 'active' AND {visible}
                       AND p.sensitivity_tier NOT IN ('sensitive', 'vaulted')
                       AND p.taken_at IS NOT NULL AND p.taken_at < ?2
                       AND v.photo_id IS NULL"
                ))
                .map_err(Error::storage)?;
            let mapped = stmt
                .query_map(params![bar, taken_before.0], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })
                .map_err(Error::storage)?;
            mapped
                .collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };

        let mut scored: Vec<(f64, Gem, Option<String>)> = Vec::new();
        for (id, taken, group, aesthetic, kind, title, captions) in rows {
            // Work is not a memory to resurface, however well it is lit.
            if kind.as_deref() == Some("job") {
                continue;
            }
            let occasion = title.filter(|_| kind.is_some());
            let people = captions.as_deref().is_some_and(mentions_people);
            let score = aesthetic
                + if occasion.is_some() {
                    OCCASION_LIFT
                } else {
                    0.0
                }
                + if people { PEOPLE_LIFT } else { 0.0 };
            scored.push((
                score,
                Gem {
                    photo: PhotoId(id),
                    taken_at: Timestamp(taken),
                    occasion,
                    people,
                },
                group,
            ));
        }
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.photo.0.cmp(&b.1.photo.0))
        });

        let mut bursts = std::collections::HashSet::new();
        let mut per_day = std::collections::HashMap::<i64, usize>::new();
        let mut out = Vec::new();
        for (_, gem, group) in scored {
            if out.len() >= limit {
                break;
            }
            if let Some(g) = group {
                if !bursts.insert(g) {
                    continue;
                }
            }
            let day = per_day
                .entry(gem.taken_at.0.div_euclid(86_400_000))
                .or_default();
            if *day >= GEMS_PER_DAY {
                continue;
            }
            *day += 1;
            out.push(gem);
        }
        Ok(out)
    }

    fn on_this_day(
        &self,
        month: u32,
        day: u32,
        before_year: i32,
        per_year: usize,
    ) -> Result<Vec<(i32, PhotoId)>> {
        let visible = self.visible("p");
        let rows: Vec<(i32, i64, Option<String>)> = {
            let conn = self.lock();
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT CAST(strftime('%Y', p.taken_at / 1000, 'unixepoch') AS INTEGER) AS y,
                            p.id, p.live_photo_pair_id
                     FROM photo p LEFT JOIN appearance a ON a.photo_id = p.id
                     WHERE p.taken_at IS NOT NULL
                       AND strftime('%m-%d', p.taken_at / 1000, 'unixepoch') = ?1
                       AND p.status = 'active' AND {visible}
                       AND p.sensitivity_tier NOT IN ('sensitive', 'vaulted')
                       AND (a.kind IS NULL OR a.kind = 'photo')
                       AND y < ?2
                     ORDER BY y DESC, COALESCE(a.aesthetic, 0) DESC, p.taken_at, p.id"
                ))
                .map_err(Error::storage)?;
            let mapped = stmt
                .query_map(
                    rusqlite::params![format!("{month:02}-{day:02}"), before_year],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Error::storage)?;
            mapped
                .collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };
        // One frame per burst, and the one the timeline shows for it — so
        // the same moment does not fill a year, and looks the same here as
        // everywhere else.
        let mut seen = std::collections::HashSet::new();
        let mut counts = std::collections::HashMap::<i32, usize>::new();
        let mut out = Vec::new();
        for (year, id, group) in rows {
            let id = match group {
                Some(g) => {
                    if !seen.insert(g.clone()) {
                        continue;
                    }
                    self.best_in_group(&g)?.unwrap_or(PhotoId(id))
                }
                None => PhotoId(id),
            };
            let n = counts.entry(year).or_default();
            if *n < per_year {
                *n += 1;
                out.push((year, id));
            }
        }
        Ok(out)
    }

    fn color_counts(&self, limit: usize) -> Result<Vec<ColorCount>> {
        let visible = self.visible("p");
        let conn = self.lock();
        // `MAX(c.fraction)` makes SQLite take the bare `c.hex` from the row
        // that matched the aggregate — i.e. the most representative swatch.
        let mut stmt = conn
            .prepare(&format!(
                "SELECT c.name, c.hex, COUNT(*) AS n, MAX(c.fraction)
                     FROM photo_color c
                     JOIN photo p ON p.id = c.photo_id
                     WHERE p.status = 'active' AND {visible}
                     GROUP BY c.name
                     ORDER BY n DESC, c.name LIMIT ?1"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok(ColorCount {
                    name: r.get(0)?,
                    hex: r.get(1)?,
                    photos: r.get::<_, i64>(2)? as u64,
                })
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn kind_counts(&self) -> Result<Vec<KindCount>> {
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT a.kind, COUNT(*) AS n FROM appearance a
                     JOIN photo p ON p.id = a.photo_id
                     WHERE p.status = 'active' AND {visible}
                     GROUP BY a.kind ORDER BY n DESC, a.kind"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (kind, n) = r.map_err(Error::storage)?;
            out.push(KindCount {
                kind: MediaKind::parse(&kind)?,
                photos: n as u64,
            });
        }
        Ok(out)
    }
}

/// How far being at a trip or gathering lifts a gem, on the 0–1 aesthetic
/// scale: enough to put a good party photo ahead of a slightly better
/// empty landscape, not enough to lift a poor one over the bar.
const OCCASION_LIFT: f64 = 0.15;
/// How far people in it lift a gem.
const PEOPLE_LIFT: f64 = 0.10;
/// At most this many gems from any one day.
const GEMS_PER_DAY: usize = 2;

/// Whether a caption says there are people in the picture. Words, not
/// faces: the face layer is not read for this, and its detector is still a
/// stand-in.
fn mentions_people(caption: &str) -> bool {
    const PEOPLE: &[&str] = &[
        "person",
        "people",
        "man",
        "men",
        "woman",
        "women",
        "child",
        "children",
        "kid",
        "kids",
        "boy",
        "boys",
        "girl",
        "girls",
        "baby",
        "family",
        "friends",
        "couple",
        "bride",
        "groom",
        "group",
        "crowd",
        "smiling",
        "grandmother",
        "grandfather",
        "mother",
        "father",
        "son",
        "daughter",
        "toddler",
    ];
    caption
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| PEOPLE.contains(&w))
}
