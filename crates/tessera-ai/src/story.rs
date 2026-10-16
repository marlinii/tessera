//! Stories (spec §10.5): a space's photos, from everyone in it, told as one.
//!
//! Three ways of telling, one machinery:
//!
//! - an **event** — everyone's angle of one occasion merged into a single
//!   timeline, chaptered by the pauses in it;
//! - **progress** — a job site, a build, a garden: one chapter per day,
//!   counted from the first, saying who was there and where was new;
//! - a **year** — one chapter per month, a dozen photos each: the best of
//!   it, but no more than two from any one day while other days are left,
//!   and one a moment while other moments are left.
//!
//! Where photos carry a quality score, each chapter names its best one as
//! its cover. Without scores (a library whose appearance pass has not run,
//! a share that carries no facts) a year falls back to spreading its
//! dozen evenly over the month, and no chapter has a cover.
//!
//! Within a chapter, photos taken within a few minutes of each other are one
//! *moment*; a moment more than one person caught is said to be seen from
//! that many angles — the thing a merged album has that no one's own does.
//!
//! Everything said comes from facts the photos carry — times, places, the
//! captions a real model wrote — and from who added them. Nothing is
//! invented: a chapter with no places and no captions says how many photos
//! and whose, and stops. The caller decides what goes in, so a member's
//! story holds only what their share lets them see.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::rollup::{caption_words, datetime, day_key, fmt_date, fmt_range, top_terms};

/// A new moment, in an event, after this long without a photo.
const CHAPTER_GAP_MS: i64 = 45 * 60 * 1000;
/// Photos this close together are one moment.
const MOMENT_GAP_MS: i64 = 3 * 60 * 1000;
/// How many photos a month shows in a year.
const MONTH_PICKS: usize = 12;
/// How many places and caption words a chapter names.
const NAMED: usize = 3;
/// How many of a month's dozen one day may take while other days have
/// photos left to give.
const PER_DAY: usize = 2;

const DAY_MS: i64 = 86_400_000;

/// One photo going into a story.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct StoryPhoto {
    /// Its content hash — the name it has on every hub.
    pub photo: String,
    /// Its id in this library, when it is in this library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    /// When it was taken, Unix ms.
    pub taken_at: Option<i64>,
    /// The town, when known and allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// A description a real model wrote, when allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Who added it.
    pub by: String,
    /// How good a photograph it is, `0.0..=1.0`, when that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
}

/// Which way to tell it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoryKind {
    /// One occasion, chaptered by its pauses.
    #[default]
    Event,
    /// Day by day, counted from the first.
    Progress,
    /// Month by month.
    Year,
}

/// Someone whose photos are in it, and how many.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Credit {
    /// Their name.
    pub name: String,
    /// How many of the story's photos are theirs.
    pub photos: usize,
}

/// Photos a few minutes apart: one moment.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Moment {
    /// The photos, in time order.
    pub photos: Vec<StoryPhoto>,
    /// How many people caught it.
    pub angles: usize,
}

/// One part of the story.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Chapter {
    /// What it is called: a time, a day, a month.
    pub heading: String,
    /// What can be said of it.
    pub text: String,
    /// Its best photo, by content hash, when its photos are scored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    /// Its moments, in time order.
    pub moments: Vec<Moment>,
}

/// A told story.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Story {
    /// How it was told.
    pub kind: StoryKind,
    /// Its title — the space's name.
    pub title: String,
    /// The dates it covers, when any photo has one.
    pub when: Option<String>,
    /// One line about the whole.
    pub summary: String,
    /// Everyone in it, most photos first.
    pub people: Vec<Credit>,
    /// Its chapters, in time order; undated photos last.
    pub chapters: Vec<Chapter>,
}

/// Tell `photos` as `kind`, under `title`.
pub fn tell(title: &str, kind: StoryKind, mut photos: Vec<StoryPhoto>) -> Story {
    photos.sort_by(|a, b| {
        (a.taken_at.is_none(), a.taken_at, &a.photo).cmp(&(
            b.taken_at.is_none(),
            b.taken_at,
            &b.photo,
        ))
    });
    let split = photos.partition_point(|p| p.taken_at.is_some());
    let undated = photos.split_off(split);
    let dated = photos;

    let groups: Vec<Vec<StoryPhoto>> = match kind {
        StoryKind::Event => split_on_gaps(dated.clone(), CHAPTER_GAP_MS),
        StoryKind::Progress => group_by(dated.clone(), |ms| {
            let (y, d) = day_key(ms);
            i64::from(y) * 1000 + i64::from(d)
        }),
        StoryKind::Year => group_by(dated.clone(), |ms| {
            let dt = datetime(ms);
            i64::from(dt.year()) * 100 + dt.month() as i64
        }),
    };

    let total = dated.len() + undated.len();
    let people = credits(dated.iter().chain(undated.iter()));
    let first = dated.first().and_then(|p| p.taken_at);
    let last = dated.last().and_then(|p| p.taken_at);
    let one_day = match (first, last) {
        (Some(a), Some(b)) => day_key(a) == day_key(b),
        _ => true,
    };
    let mut seen_places: HashSet<String> = HashSet::new();
    let mut chapters = Vec::new();
    for (i, group) in groups.into_iter().enumerate() {
        let start = group[0].taken_at.unwrap_or_default();
        let end = group[group.len() - 1].taken_at.unwrap_or_default();
        let all: Vec<&StoryPhoto> = group.iter().collect();
        let (heading, mut text) = match kind {
            StoryKind::Event => {
                let span = clock_range(start, end);
                let heading = if one_day {
                    span
                } else {
                    format!("{} · {span}", weekday_date(start))
                };
                (heading, describe(&all, all.len()))
            }
            StoryKind::Progress => {
                let number = day_number(first.unwrap_or(start), start);
                (
                    format!("Day {number} · {}", weekday_date(start)),
                    describe(&all, all.len()),
                )
            }
            StoryKind::Year => {
                let shown = all.len().min(MONTH_PICKS);
                (
                    format!("{} {}", month_long(start), datetime(start).year()),
                    describe(&all, shown),
                )
            }
        };
        // What a day of progress adds: where the work reached that it had
        // not before. Not said of the first day, when everywhere is new.
        let places: Vec<String> = distinct(group.iter().filter_map(|p| p.place.clone()));
        if kind == StoryKind::Progress && i > 0 {
            let new: Vec<&String> = places
                .iter()
                .filter(|p| !seen_places.contains(*p))
                .collect();
            if !new.is_empty() {
                let _ = write!(
                    text,
                    " First time at {}.",
                    and_list(&new.iter().map(|s| s.as_str()).collect::<Vec<_>>())
                );
            }
        }
        seen_places.extend(places);

        let shown = match kind {
            StoryKind::Year => choose(group, MONTH_PICKS),
            _ => group,
        };
        let cover = best(&shown).map(|p| p.photo.clone());
        let moments = moments(shown);
        let caught = moments.iter().filter(|m| m.angles > 1).count();
        if caught > 0 && kind != StoryKind::Year {
            let _ = write!(
                text,
                " {} caught from more than one side.",
                if caught == 1 {
                    "One moment".to_string()
                } else {
                    format!("{caught} moments")
                }
            );
        }
        chapters.push(Chapter {
            heading,
            text,
            cover,
            moments,
        });
    }
    if !undated.is_empty() {
        let all: Vec<&StoryPhoto> = undated.iter().collect();
        let text = describe(&all, all.len());
        chapters.push(Chapter {
            heading: "Undated".into(),
            text,
            cover: best(&undated).map(|p| p.photo.clone()),
            moments: undated
                .into_iter()
                .map(|p| Moment {
                    photos: vec![p],
                    angles: 1,
                })
                .collect(),
        });
    }

    let mut summary = format!(
        "{} from {}",
        plural(total, "photo"),
        if people.len() == 1 {
            "1 person".to_string()
        } else {
            format!("{} people", people.len())
        }
    );
    if let (Some(a), Some(b)) = (first, last) {
        match kind {
            StoryKind::Event if one_day => {
                let _ = write!(summary, ", {}", clock_range(a, b));
            }
            StoryKind::Progress => {
                let days = distinct(dated.iter().filter_map(|p| p.taken_at.map(day_key))).len();
                let span = day_number(a, b) as usize;
                if days == span {
                    let _ = write!(summary, ", over {}", plural(span, "day"));
                } else {
                    let _ = write!(
                        summary,
                        ", {} with photos over {}",
                        plural(days, "day"),
                        plural(span, "day")
                    );
                }
            }
            _ => {}
        }
    }
    summary.push('.');

    Story {
        kind,
        title: title.to_string(),
        when: first.zip(last).map(|(a, b)| fmt_range(a, b)),
        summary,
        people,
        chapters,
    }
}

/// Split time-ordered photos wherever more than `gap` passes between two.
fn split_on_gaps(photos: Vec<StoryPhoto>, gap: i64) -> Vec<Vec<StoryPhoto>> {
    let mut out: Vec<Vec<StoryPhoto>> = Vec::new();
    for p in photos {
        let t = p.taken_at.unwrap_or_default();
        match out.last_mut() {
            Some(g) if t - g[g.len() - 1].taken_at.unwrap_or_default() <= gap => g.push(p),
            _ => out.push(vec![p]),
        }
    }
    out
}

/// Group time-ordered photos by a calendar key of their time.
fn group_by(photos: Vec<StoryPhoto>, key: impl Fn(i64) -> i64) -> Vec<Vec<StoryPhoto>> {
    let mut out: Vec<(i64, Vec<StoryPhoto>)> = Vec::new();
    for p in photos {
        let k = key(p.taken_at.unwrap_or_default());
        match out.last_mut() {
            Some((last, g)) if *last == k => g.push(p),
            _ => out.push((k, vec![p])),
        }
    }
    out.into_iter().map(|(_, g)| g).collect()
}

/// At most `n` of time-ordered photos, evenly spread, first and last kept.
fn spread(photos: Vec<StoryPhoto>, n: usize) -> Vec<StoryPhoto> {
    let len = photos.len();
    if len <= n {
        return photos;
    }
    let wanted: HashSet<usize> = (0..n).map(|i| i * (len - 1) / (n - 1)).collect();
    photos
        .into_iter()
        .enumerate()
        .filter(|(i, _)| wanted.contains(i))
        .map(|(_, p)| p)
        .collect()
}

/// The best-scored photo, when any is scored and there is a choice; the
/// earliest of equals.
fn best(photos: &[StoryPhoto]) -> Option<&StoryPhoto> {
    if photos.len() < 2 {
        return None;
    }
    photos.iter().filter(|p| p.score.is_some()).fold(
        None,
        |top: Option<&StoryPhoto>, p| match top {
            Some(t) if t.score >= p.score => Some(t),
            _ => Some(p),
        },
    )
}

/// At most `n` of a month's time-ordered photos, in time order: the best
/// first, each from a moment none chosen is from, no day giving more than
/// `PER_DAY` — each limit dropped only once nothing left meets it, so a
/// month of one afternoon still shows a dozen. Unscored photos rank last
/// and among themselves by time. When none is scored there is no "best"
/// to choose, and the dozen is spread evenly over the month instead.
fn choose(photos: Vec<StoryPhoto>, n: usize) -> Vec<StoryPhoto> {
    if photos.len() <= n || photos.iter().all(|p| p.score.is_none()) {
        return spread(photos, n);
    }
    // Which moment and which day each photo is of, by index.
    let mut moment = Vec::with_capacity(photos.len());
    let mut m = 0usize;
    for (i, p) in photos.iter().enumerate() {
        let t = p.taken_at.unwrap_or_default();
        if i > 0 && t - photos[i - 1].taken_at.unwrap_or_default() > MOMENT_GAP_MS {
            m += 1;
        }
        moment.push(m);
    }
    let day: Vec<(i32, u16)> = photos
        .iter()
        .map(|p| day_key(p.taken_at.unwrap_or_default()))
        .collect();
    let mut order: Vec<usize> = (0..photos.len()).collect();
    order.sort_by(|&a, &b| {
        let (sa, sb) = (photos[a].score, photos[b].score);
        sb.partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });

    let mut taken = vec![false; photos.len()];
    let mut moments_used = HashSet::new();
    let mut per_day: HashMap<(i32, u16), usize> = HashMap::new();
    let mut count = 0;
    // Strictest first: a new moment and a day under its share; then any
    // new moment; then anything.
    for pass in 0..3 {
        for &i in &order {
            if count == n {
                break;
            }
            if taken[i]
                || (pass < 2 && moments_used.contains(&moment[i]))
                || (pass < 1 && per_day.get(&day[i]).copied().unwrap_or(0) >= PER_DAY)
            {
                continue;
            }
            taken[i] = true;
            moments_used.insert(moment[i]);
            *per_day.entry(day[i]).or_default() += 1;
            count += 1;
        }
    }
    photos
        .into_iter()
        .zip(taken)
        .filter(|(_, t)| *t)
        .map(|(p, _)| p)
        .collect()
}

fn moments(photos: Vec<StoryPhoto>) -> Vec<Moment> {
    split_on_gaps(photos, MOMENT_GAP_MS)
        .into_iter()
        .map(|photos| Moment {
            angles: distinct(photos.iter().map(|p| p.by.clone())).len(),
            photos,
        })
        .collect()
}

/// What can be said of some photos: how many, whose, where, of what.
/// `shown` is how many of them the chapter shows.
fn describe(photos: &[&StoryPhoto], shown: usize) -> String {
    let mut text = plural(photos.len(), "photo");
    let people = credits(photos.iter().copied());
    let names: Vec<&str> = people.iter().map(|c| c.name.as_str()).collect();
    let _ = write!(text, " by {}", and_list(&names));
    let places = ranked(photos.iter().filter_map(|p| p.place.clone()));
    if !places.is_empty() {
        let named: Vec<&str> = places.iter().take(NAMED).map(String::as_str).collect();
        let _ = write!(text, ", in {}", and_list(&named));
    }
    text.push('.');
    if shown < photos.len() {
        let _ = write!(text, " {shown} of them here.");
    }
    let words: Vec<String> = photos
        .iter()
        .filter_map(|p| p.caption.as_deref())
        .flat_map(caption_words)
        .collect();
    let terms = top_terms(words.iter().map(String::as_str), NAMED);
    if !terms.is_empty() {
        let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
        let _ = write!(text, " Seen most: {}.", and_list(&terms));
    }
    text
}

fn credits<'a>(photos: impl Iterator<Item = &'a StoryPhoto>) -> Vec<Credit> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for p in photos {
        *counts.entry(p.by.clone()).or_default() += 1;
    }
    let mut out: Vec<Credit> = counts
        .into_iter()
        .map(|(name, photos)| Credit { name, photos })
        .collect();
    out.sort_by(|a, b| b.photos.cmp(&a.photos).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Distinct values, most frequent first, ties alphabetical.
fn ranked(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for v in values {
        *counts.entry(v).or_default() += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.into_iter().map(|(v, _)| v).collect()
}

/// Distinct values in first-seen order.
fn distinct<T: Eq + std::hash::Hash + Clone>(values: impl Iterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    values.filter(|v| seen.insert(v.clone())).collect()
}

fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Which day of the work `at` falls on, counting `first`'s day as day 1.
fn day_number(first: i64, at: i64) -> i64 {
    let midnight = |ms: i64| ms.div_euclid(DAY_MS);
    midnight(at) - midnight(first) + 1
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn month_long(ms: i64) -> &'static str {
    MONTHS_LONG[datetime(ms).month() as usize - 1]
}

/// `"Sat, Jul 1, 2026"`.
fn weekday_date(ms: i64) -> String {
    let dt = datetime(ms);
    format!(
        "{}, {}",
        WEEKDAYS[dt.weekday().number_days_from_monday() as usize],
        fmt_date(ms)
    )
}

/// `"2:10 PM"`.
fn clock(ms: i64) -> String {
    let dt = datetime(ms);
    let (h, m) = (dt.hour(), dt.minute());
    let half = if h < 12 { "AM" } else { "PM" };
    let h12 = match h % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{m:02} {half}")
}

/// `"2:10 – 4:05 PM"`, or one time when they are the same minute.
fn clock_range(start: i64, end: i64) -> String {
    let (a, b) = (clock(start), clock(end));
    if a == b {
        return a;
    }
    match (a.rsplit_once(' '), b.rsplit_once(' ')) {
        (Some((ta, ha)), Some((tb, hb))) if ha == hb => format!("{ta} – {tb} {hb}"),
        _ => format!("{a} – {b}"),
    }
}

/// A picture for a story's page: its type and bytes.
pub struct Picture {
    /// Its media type.
    pub mime: String,
    /// The image.
    pub bytes: Vec<u8>,
}

/// The story as one web page that needs nothing else: its pictures inside
/// it, its styles inside it, readable light or dark, on a phone or a
/// screen. `pictures` is by content hash; a photo with none is left as a
/// blank with its time, so a story of a share that carries no pictures still
/// reads.
pub fn to_html(story: &Story, pictures: &HashMap<String, Picture>) -> String {
    let mut h = String::new();
    let _ = write!(
        h,
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style></head><body><main>",
        esc(&story.title)
    );
    let _ = write!(h, "<header><h1>{}</h1>", esc(&story.title));
    if let Some(when) = &story.when {
        let _ = write!(h, "<p class=\"when\">{}</p>", esc(when));
    }
    let _ = write!(h, "<p class=\"summary\">{}</p>", esc(&story.summary));
    let credits: Vec<String> = story
        .people
        .iter()
        .map(|c| format!("{} ({})", esc(&c.name), c.photos))
        .collect();
    let _ = write!(
        h,
        "<p class=\"people\">Photos by {}</p></header>",
        credits.join(" · ")
    );
    for chapter in &story.chapters {
        let _ = write!(
            h,
            "<section><h2>{}</h2><p>{}</p>",
            esc(&chapter.heading),
            esc(&chapter.text)
        );
        h.push_str("<div class=\"moments\">");
        for moment in &chapter.moments {
            let class = if moment.angles > 1 {
                "moment angles"
            } else {
                "moment"
            };
            let _ = write!(h, "<div class=\"{class}\">");
            if moment.angles > 1 {
                let _ = write!(h, "<p class=\"note\">{} angles</p>", moment.angles);
            }
            h.push_str("<div class=\"grid\">");
            for p in &moment.photos {
                if chapter.cover.as_deref() == Some(p.photo.as_str()) {
                    h.push_str("<figure class=\"cover\">");
                } else {
                    h.push_str("<figure>");
                }
                match pictures.get(&p.photo) {
                    Some(pic) => {
                        let _ = write!(
                            h,
                            "<img loading=\"lazy\" alt=\"{}\" src=\"data:{};base64,{}\">",
                            esc(p.caption.as_deref().unwrap_or("")),
                            esc(&pic.mime),
                            base64(&pic.bytes)
                        );
                    }
                    None => h.push_str("<div class=\"blank\"></div>"),
                }
                let mut line = esc(&p.by);
                if let Some(t) = p.taken_at {
                    let _ = write!(line, " · {}", clock(t));
                }
                let _ = write!(h, "<figcaption>{line}");
                if let Some(c) = &p.caption {
                    let _ = write!(h, "<span>{}</span>", esc(c));
                }
                h.push_str("</figcaption></figure>");
            }
            h.push_str("</div></div>");
        }
        h.push_str("</div></section>");
    }
    h.push_str("<footer>Made with Tessera from a shared space.</footer></main></body></html>\n");
    h
}

const STYLE: &str = ":root{--bg:#faf8f4;--fg:#1d1b18;--muted:#6b665e;--line:#e4dfd6;--accent:#8a5a2b}\
@media (prefers-color-scheme:dark){:root{--bg:#16150f;--fg:#ece8df;--muted:#a39d91;--line:#2e2b25;--accent:#d9a46a}}\
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:16px/1.5 Georgia,'Times New Roman',serif}\
main{max-width:980px;margin:0 auto;padding:32px 16px 64px}h1{font-size:2.4em;margin:0 0 4px;line-height:1.1}\
h2{font-size:1.3em;margin:40px 0 4px;color:var(--accent)}header{border-bottom:1px solid var(--line);padding-bottom:16px}\
.when{margin:0;color:var(--muted)}.summary{margin:8px 0 0}.people{margin:4px 0 0;color:var(--muted);font-size:.9em}\
section>p{margin:0 0 12px;color:var(--muted)}.moments{display:flex;flex-wrap:wrap;gap:12px;align-items:flex-start}.moment{display:flex;flex-direction:column}\
.angles{border-left:3px solid var(--accent);padding-left:8px}\
.note{margin:0 0 6px;font-size:.8em;color:var(--accent);text-transform:uppercase;letter-spacing:.06em}\
.grid{display:flex;flex-wrap:wrap;gap:10px}figure{margin:0;width:180px}figure.cover{width:min(370px,100%)}\
img,.blank{display:block;width:100%;aspect-ratio:4/3;object-fit:cover;border-radius:4px;background:var(--line)}\
figcaption{font-size:.78em;color:var(--muted);margin-top:4px}figcaption span{display:block;color:var(--fg)}\
footer{margin-top:48px;color:var(--muted);font-size:.8em;text-align:center}";

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = match chunk {
            [a, b, c] => u32::from(*a) << 16 | u32::from(*b) << 8 | u32::from(*c),
            [a, b] => u32::from(*a) << 16 | u32::from(*b) << 8,
            [a] => u32::from(*a) << 16,
            _ => unreachable!(),
        };
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;
    /// Sat, Jul 4 2026, 2:00 PM UTC.
    const PARTY: i64 = 1_783_173_600_000;

    fn p(hash: &str, at: Option<i64>, by: &str) -> StoryPhoto {
        StoryPhoto {
            photo: hash.into(),
            id: None,
            taken_at: at,
            place: None,
            caption: None,
            by: by.into(),
            score: None,
        }
    }

    fn shown(chapter: &Chapter) -> Vec<&str> {
        chapter
            .moments
            .iter()
            .flat_map(|m| m.photos.iter().map(|p| p.photo.as_str()))
            .collect()
    }

    #[test]
    fn an_event_is_chaptered_by_its_pauses_and_merges_everyones_angles() {
        let mut photos = vec![
            p("a", Some(PARTY), "Mom"),
            p("b", Some(PARTY + MIN), "Sister"),
            p("c", Some(PARTY + 20 * MIN), "Mom"),
            // An hour's pause: a new chapter.
            p("d", Some(PARTY + 90 * MIN), "Sister"),
            p("e", None, "Cousin"),
        ];
        for x in &mut photos[..3] {
            x.place = Some("Belleville".into());
        }
        photos[0].caption = Some("A cake with candles on a table".into());
        photos[1].caption = Some("Children around a cake".into());
        let story = tell("Reunion", StoryKind::Event, photos);
        assert_eq!(story.when.as_deref(), Some("Jul 4, 2026"));
        assert_eq!(story.summary, "5 photos from 3 people, 2:00 – 3:30 PM.");
        let headings: Vec<&str> = story.chapters.iter().map(|c| c.heading.as_str()).collect();
        assert_eq!(headings, ["2:00 – 2:20 PM", "3:30 PM", "Undated"]);
        let first = &story.chapters[0];
        assert_eq!(
            first.text,
            "3 photos by Mom and Sister, in Belleville. Seen most: cake. One moment caught from more than one side."
        );
        assert_eq!(first.moments.len(), 2);
        assert_eq!(first.moments[0].angles, 2);
        assert_eq!(story.people[0].name, "Mom");
        assert_eq!(story.people.len(), 3);
    }

    #[test]
    fn progress_counts_days_from_the_first_and_says_where_is_new() {
        let mut photos = vec![
            p("a", Some(PARTY), "Crew A"),
            p("b", Some(PARTY + DAY_MS), "Crew B"),
            p("c", Some(PARTY + 7 * DAY_MS), "Crew A"),
        ];
        photos[0].place = Some("Sauget".into());
        photos[1].place = Some("Sauget".into());
        photos[2].place = Some("Cahokia".into());
        let story = tell("Job 42", StoryKind::Progress, photos);
        let headings: Vec<&str> = story.chapters.iter().map(|c| c.heading.as_str()).collect();
        assert_eq!(
            headings,
            [
                "Day 1 · Sat, Jul 4, 2026",
                "Day 2 · Sun, Jul 5, 2026",
                "Day 8 · Sat, Jul 11, 2026"
            ]
        );
        assert!(!story.chapters[1].text.contains("First time"));
        let one = tell(
            "Job 1",
            StoryKind::Progress,
            vec![p("x", Some(PARTY), "Crew A")],
        );
        assert_eq!(one.summary, "1 photo from 1 person, over 1 day.");
        assert!(story.chapters[2].text.ends_with("First time at Cahokia."));
        assert_eq!(
            story.summary,
            "3 photos from 2 people, 3 days with photos over 8 days."
        );
    }

    #[test]
    fn a_year_shows_a_dozen_a_month_spread_over_it() {
        let photos: Vec<StoryPhoto> = (0..30)
            .map(|i| p(&format!("{i:02}"), Some(PARTY + i * 3_600_000), "Mom"))
            .collect();
        let story = tell("2026", StoryKind::Year, photos);
        assert_eq!(story.chapters.len(), 1);
        assert_eq!(story.chapters[0].heading, "July 2026");
        let shown: Vec<&str> = story.chapters[0]
            .moments
            .iter()
            .flat_map(|m| m.photos.iter().map(|p| p.photo.as_str()))
            .collect();
        assert_eq!(shown.len(), 12);
        assert_eq!(shown.first(), Some(&"00"));
        assert_eq!(shown.last(), Some(&"29"));
        assert!(story.chapters[0]
            .text
            .starts_with("30 photos by Mom. 12 of them here."));
    }

    #[test]
    fn a_scored_year_shows_the_best_of_each_month_not_one_afternoons_burst() {
        // One afternoon of 20 near-identical frames, all excellent, and ten
        // other days with one decent photo each.
        let mut photos: Vec<StoryPhoto> = (0..20)
            .map(|i| {
                let mut x = p(&format!("burst{i:02}"), Some(PARTY + i * 10_000), "Mom");
                x.score = Some(0.9 + i as f32 * 0.001);
                x
            })
            .collect();
        for d in 1..=10 {
            let mut x = p(&format!("day{d:02}"), Some(PARTY + d * DAY_MS), "Sister");
            x.score = Some(0.4 + d as f32 * 0.01);
            photos.push(x);
        }
        let story = tell("2026", StoryKind::Year, photos);
        let chapter = &story.chapters[0];
        let shown = shown(chapter);
        assert_eq!(shown.len(), 12);
        // The burst gives its best frame first; every other day is shown
        // before the burst gives a second.
        assert!(shown.contains(&"burst19"));
        for d in 1..=10 {
            assert!(shown.contains(&format!("day{d:02}").as_str()), "day {d}");
        }
        assert_eq!(shown.iter().filter(|s| s.starts_with("burst")).count(), 2);
        assert_eq!(chapter.cover.as_deref(), Some("burst19"));
    }

    #[test]
    fn a_month_of_one_afternoon_still_shows_a_dozen_and_the_best_of_it() {
        let photos: Vec<StoryPhoto> = (0..40)
            .map(|i| {
                let mut x = p(&format!("{i:02}"), Some(PARTY + i * 10 * MIN), "Mom");
                // Every fourth photo is the good one.
                x.score = Some(if i % 4 == 0 { 0.8 } else { 0.2 });
                x
            })
            .collect();
        let story = tell("2026", StoryKind::Year, photos);
        let shown = shown(&story.chapters[0]);
        assert_eq!(shown.len(), 12);
        let good = shown
            .iter()
            .filter(|s| s.parse::<usize>().unwrap() % 4 == 0)
            .count();
        assert_eq!(good, 10, "all ten good ones, then the next best");
        // In time order on the page.
        let mut sorted = shown.clone();
        sorted.sort();
        assert_eq!(shown, sorted);
    }

    #[test]
    fn an_unscored_story_has_no_covers() {
        let story = tell(
            "Reunion",
            StoryKind::Event,
            vec![p("a", Some(PARTY), "Mom"), p("b", Some(PARTY + MIN), "Mom")],
        );
        assert_eq!(story.chapters[0].cover, None);
        let mut scored = p("c", Some(PARTY), "Mom");
        scored.score = Some(0.5);
        let story = tell(
            "Reunion",
            StoryKind::Event,
            vec![p("a", Some(PARTY + MIN), "Mom"), scored],
        );
        assert_eq!(story.chapters[0].cover.as_deref(), Some("c"));
        assert!(to_html(&story, &HashMap::new()).contains("<figure class=\"cover\">"));
        // One photo is not a choice: no cover.
        let mut alone = p("d", Some(PARTY), "Mom");
        alone.score = Some(0.9);
        assert_eq!(
            tell("One", StoryKind::Event, vec![alone]).chapters[0].cover,
            None
        );
    }

    #[test]
    fn the_page_needs_nothing_else_and_escapes_what_it_is_told() {
        let mut photo = p("a", Some(PARTY), "<Mom>");
        photo.caption = Some("\"quoted\" & more".into());
        let story = tell("Tom & Jerry's", StoryKind::Event, vec![photo]);
        let pictures = HashMap::from([(
            "a".to_string(),
            Picture {
                mime: "image/jpeg".into(),
                bytes: b"hello".to_vec(),
            },
        )]);
        let html = to_html(&story, &pictures);
        assert!(html.contains("<title>Tom &amp; Jerry&#39;s</title>"));
        assert!(html.contains("&lt;Mom&gt;"));
        assert!(html.contains("&quot;quoted&quot; &amp; more"));
        assert!(html.contains("data:image/jpeg;base64,aGVsbG8="));
        assert!(!html.contains("http"), "nothing fetched from anywhere");
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }
}
