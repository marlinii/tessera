//! Run the appearance analyzer over image files and print what it sees.
//!
//! ```text
//! cargo run --example appearance_demo -- photo.jpg screenshot.png …
//! ```
//!
//! No model weights and no downloads — this is the Pass 2 pixel analyzer
//! exactly as the daemon runs it, minus the store. Useful for sanity-checking
//! classification and the color vocabulary against real files.

use std::path::Path;
use std::time::Instant;

use tessera_ai::{AppearanceAnalyzer, PhotoSignals, PixelAnalyzer};

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: appearance_demo <image> [image…]");
        std::process::exit(2);
    }

    let analyzer = PixelAnalyzer::new();
    for path in &paths {
        let started = Instant::now();
        let image = match image::open(path) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        // Standing in for the store: no OCR facts, no camera EXIF, so this
        // leans entirely on the pixels — the hardest case for the classifier.
        let out = analyzer
            .analyze(Path::new(path), &image, PhotoSignals::default())
            .expect("analysis is infallible for a decoded image");
        let colors: Vec<String> = out
            .colors
            .iter()
            .map(|c| format!("{} {} {:.0}%", c.name, c.hex, c.fraction * 100.0))
            .collect();
        println!(
            "{:<48} {:>10}  aesthetic {:.2}  sharp {:.2}  exposure {:.2}  color {:.2}  [{}]  {}ms",
            Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path),
            out.kind.as_str(),
            out.aesthetic,
            out.sharpness,
            out.exposure,
            out.colorfulness,
            colors.join(", "),
            started.elapsed().as_millis(),
        );
    }
}
