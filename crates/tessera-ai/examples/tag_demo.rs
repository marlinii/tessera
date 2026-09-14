//! Tag real images with the real embedder — the Pass 2 object tagger as the
//! daemon runs it.
//!
//! ```text
//! cargo run --release --features clip --example tag_demo -- photo.jpg [photo.jpg …]
//! ```
//!
//! Prints the tags that clear the confidence floors, then the next few
//! candidates that did not, so the thresholds can be judged rather than
//! trusted.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use tessera_ai::objects::ObjectDetector;
use tessera_ai::{ClipEmbedder, EmbeddingTagger};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: tag_demo <image> [image…]");
        std::process::exit(2);
    }

    let started = Instant::now();
    eprintln!("loading CLIP (first run downloads weights, then cached)…");
    let embedder = Arc::new(ClipEmbedder::load()?);
    let tagger = EmbeddingTagger::new(embedder)?;
    eprintln!(
        "ready: {} labels embedded in {:.1}s\n",
        tagger.vocabulary_size(),
        started.elapsed().as_secs_f32()
    );

    for path in &paths {
        let image = match image::open(path) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        let started = Instant::now();
        let tags = tagger.detect(Path::new(path), &image)?;
        let elapsed = started.elapsed().as_millis();
        let ranked = tagger.rank(&image)?;

        println!(
            "{}  ({}ms)",
            Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path),
            elapsed
        );
        if tags.is_empty() {
            println!("  (no tag cleared the floors)");
        }
        for tag in &tags {
            println!("  ✓ {:<24} {:.0}%", tag.tag, tag.confidence * 100.0);
        }
        for (name, similarity, probability) in ranked.iter().take(8) {
            if tags.iter().any(|t| &t.tag == name) {
                continue;
            }
            println!(
                "  · {name:<24} {:.0}%  (similarity {similarity:.2})",
                probability * 100.0
            );
        }
        println!();
    }
    Ok(())
}
