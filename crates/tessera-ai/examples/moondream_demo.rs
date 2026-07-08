//! Prove the quantized Moondream captioner end-to-end on this machine.
//!
//! Run: `cargo run -p tessera-ai --release --example moondream_demo --features moondream [image]`
//! With no argument, captions a generated test scene (first run downloads
//! ~1.5 GB of weights to the HF cache).

use tessera_ai::{Captioner, MoondreamCaptioner};

/// A simple synthetic scene: green ground, blue sky, yellow sun.
fn test_scene() -> image::DynamicImage {
    let mut img = image::RgbImage::new(378, 378);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = if y > 260 {
            image::Rgb([60, 140, 40]) // ground
        } else {
            image::Rgb([90, 150, 230]) // sky
        };
        let (dx, dy) = (x as i32 - 290, y as i32 - 80);
        if dx * dx + dy * dy < 45 * 45 {
            *p = image::Rgb([250, 220, 60]); // sun
        }
    }
    image::DynamicImage::ImageRgb8(img)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let image = match std::env::args().nth(1) {
        Some(path) => {
            eprintln!("captioning {path}…");
            image::open(path)?
        }
        None => {
            eprintln!("captioning a generated test scene (sun over a green field)…");
            test_scene()
        }
    };

    eprintln!("loading Moondream 2 (first run downloads quantized weights)…");
    let t = std::time::Instant::now();
    let captioner = MoondreamCaptioner::load()?;
    eprintln!("loaded in {:.1}s", t.elapsed().as_secs_f32());

    let t = std::time::Instant::now();
    let caption = captioner.caption(&image)?;
    eprintln!("captioned in {:.1}s", t.elapsed().as_secs_f32());
    println!("caption: {caption}");
    Ok(())
}
