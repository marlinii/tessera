//! Render a caption over an image, the way `preview_edit` does.
//!
//! ```text
//! cargo run --example caption_demo -- photo.jpg "your words here" [top|center|bottom] [small|medium|large]
//! ```
//!
//! Writes the draft next to a temporary workshop directory and prints where
//! it landed. The source file is never written to — that is the point.

use std::path::{Path, PathBuf};

use tessera_index::{CaptionPosition, CaptionSize, EditOp, EditWorkshop};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(source), Some(text)) = (args.next(), args.next()) else {
        eprintln!("usage: caption_demo <image> <text> [top|center|bottom] [small|medium|large]");
        std::process::exit(2);
    };
    let position = match args.next().as_deref() {
        Some("top") => CaptionPosition::Top,
        Some("center") => CaptionPosition::Center,
        _ => CaptionPosition::Bottom,
    };
    let size = match args.next().as_deref() {
        Some("small") => CaptionSize::Small,
        Some("large") => CaptionSize::Large,
        _ => CaptionSize::Medium,
    };

    let drafts =
        PathBuf::from(std::env::var("TESSERA_DRAFTS").unwrap_or("/tmp/tessera-drafts".into()));
    let shop = EditWorkshop::new(&drafts);
    let before = std::fs::read(&source).expect("source is readable");
    match shop.render(
        Path::new(&source),
        &[EditOp::Caption {
            text,
            position,
            size,
        }],
    ) {
        Ok(preview) => {
            let after = std::fs::read(&source).expect("source is still readable");
            println!(
                "draft {} ({}x{}) -> {}",
                preview.token,
                preview.width,
                preview.height,
                preview.path.display()
            );
            println!(
                "original unchanged: {}",
                if before == after { "yes" } else { "NO" }
            );
        }
        Err(e) => {
            eprintln!("render failed: {e}");
            std::process::exit(1);
        }
    }
}
