//! What the overlay says, and what the geocoder says, side by side.
//!
//! ```sh
//! cargo run --release --example overlay_survey --features ocr -- <dir> [limit] [stride]
//! ```
//!
//! `stride` takes every Nth file, so a small sample still spans the whole
//! library rather than its first folder.
//!
//! The capture apps used in the field burn an index number, a timestamp, a
//! coordinate and a postal address into every frame. The bundled reverse
//! geocoder only knows cities of 15,000 and up, so on rural work it answers
//! with whatever town is nearest — which is how a pole in Shawneetown comes to
//! be filed under a city an hour away. This prints both, so the gap is a
//! measurement rather than an impression.

use std::path::Path;

use tessera_ai::ocr::OcrReader;
use tessera_ai::OcrsReader;
use tessera_index::geocode::ReverseGeocoder;

fn main() -> tessera_core::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: overlay_survey <dir>");
    let limit: usize = std::env::args()
        .nth(2)
        .and_then(|n| n.parse().ok())
        .unwrap_or(20);
    let stride: usize = std::env::args()
        .nth(3)
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
        .max(1);

    let mut files = walkdir(Path::new(&dir));
    files.sort();
    let files: Vec<_> = files.into_iter().step_by(stride).take(limit).collect();

    let reader = OcrsReader::load()?;
    let geo = ReverseGeocoder::bundled();

    for f in &files {
        let Ok(image) = tessera_index::decode::open(f) else {
            continue;
        };
        let bytes = std::fs::read(f).unwrap_or_default();
        let exif = tessera_index::exif::read_exif(&bytes);
        let mut located = exif.location.clone().unwrap_or_default();
        geo.enrich(&mut located);

        let regions = reader.read_text(f, &image)?;
        let stamp: Vec<tessera_index::overlay::Line<'_>> = regions
            .iter()
            .filter_map(|r| tessera_index::overlay::Line::from_region(&r.text, r.bbox.as_deref()))
            .collect();
        let read = tessera_index::overlay::read_place(&stamp);
        let lines: Vec<&str> = regions.iter().map(|r| r.text.as_str()).collect();

        println!("=== {}", f.file_name().unwrap().to_string_lossy());
        match (located.lat, located.lon) {
            (Some(lat), Some(lon)) => println!("  gps      {lat:.5}, {lon:.5}"),
            _ => println!("  gps      (none)"),
        }
        println!(
            "  geocoder {} / {} / {}",
            located.place_name.as_deref().unwrap_or("-"),
            located.admin_area.as_deref().unwrap_or("-"),
            located.country.as_deref().unwrap_or("-")
        );
        match read {
            Some(p) => println!(
                "  read     {} / {} / {}",
                p.town,
                p.county.as_deref().unwrap_or("-"),
                p.state
            ),
            None => println!("  read     -"),
        }
        println!("  overlay  {}", lines.join(" | "));
    }
    Ok(())
}

fn walkdir(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walkdir(&p));
        } else if matches!(
            p.extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
                .as_deref(),
            Some("jpg") | Some("jpeg")
        ) {
            out.push(p);
        }
    }
    out
}
