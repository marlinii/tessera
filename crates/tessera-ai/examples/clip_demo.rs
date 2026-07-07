//! Prove the real CLIP embedder works end-to-end:
//!   cargo run -p tessera-ai --example clip_demo --features clip
//!
//! Downloads OpenAI CLIP ViT-B/32 (cached after first run) and prints semantic
//! similarities — text↔text and image↔text.

use std::path::Path;

use tessera_ai::{ClipEmbedder, Embedder};

/// Cosine similarity of two already-L2-normalized vectors (a dot product).
fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn main() -> tessera_core::Result<()> {
    eprintln!("loading CLIP ViT-B/32 (first run downloads the weights)…");
    let clip = ClipEmbedder::load()?;
    eprintln!("loaded — embedding dim {}", clip.dim());

    let texts = [
        "a photo of a cat",
        "a fluffy kitten",
        "a red sports car",
        "the open ocean at sunset",
    ];
    let embs: Vec<Vec<f32>> = texts
        .iter()
        .map(|t| clip.embed_text(t))
        .collect::<tessera_core::Result<_>>()?;

    println!("\ntext ↔ text cosine similarity (higher = more related):");
    for i in 0..texts.len() {
        for j in (i + 1)..texts.len() {
            println!(
                "  {:+.3}   {}  vs  {}",
                cos(&embs[i], &embs[j]),
                texts[i],
                texts[j]
            );
        }
    }

    // Image ↔ text: embed the bundled red sample and rank colour captions.
    let img_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tessera-index/tests/fixtures/exif_sample.jpg");
    if let Ok(img) = image::open(&img_path) {
        let iv = clip.embed_image(&img)?;
        println!("\nimage (a solid red sample) ↔ caption cosine:");
        for cap in [
            "a red image",
            "a blue image",
            "green grass",
            "a starry night sky",
        ] {
            println!("  {:+.3}   {cap}", cos(&iv, &clip.embed_text(cap)?));
        }
    }

    Ok(())
}
