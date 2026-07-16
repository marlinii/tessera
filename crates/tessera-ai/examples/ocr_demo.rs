//! Demonstrates the real ocrs reader: recognizes text in an image.
//!
//! Run with:
//! ```sh
//! cargo run --example ocr_demo --features ocr -- /path/to/image.png
//! ```
//! First run downloads the detection + recognition models (~20MB) to
//! `~/.cache/ocrs/`.

use tessera_ai::ocr::OcrReader;
use tessera_ai::OcrsReader;

fn main() -> tessera_core::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: ocr_demo <image-path>");

    eprintln!("loading ocrs models (first run downloads ~20MB)…");
    let start = std::time::Instant::now();
    let reader = OcrsReader::load()?;
    eprintln!("loaded in {:.1?}", start.elapsed());

    let image = image::open(&path)
        .map_err(|e| tessera_core::Error::InvalidData(format!("open {path}: {e}")))?;
    let start = std::time::Instant::now();
    let regions = reader.read_text(std::path::Path::new(&path), &image)?;
    eprintln!("recognized in {:.1?}", start.elapsed());

    if regions.is_empty() {
        println!("(no text found)");
    }
    for r in regions {
        println!("{:40} bbox={}", r.text, r.bbox.as_deref().unwrap_or("-"));
    }
    Ok(())
}
