//! Redraw one photo in every painted style, and say how long each took.
//!
//! `cargo run --release --example studio_demo --features studio -p tessera-ai -- <photo> <out-dir> [style…]`

use std::time::Instant;

use tessera_ai::{DiffusionStudio, Studio, StudioOp};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let photo = args.next().ok_or("which photo?")?;
    let out = std::path::PathBuf::from(args.next().ok_or("where to?")?);
    let asked: Vec<String> = args.collect();
    std::fs::create_dir_all(&out)?;

    if asked.iter().any(|a| a.starts_with("expand:")) {
        // Painting beyond a photo needs the inpainting model too.
        DiffusionStudio::fetch()?;
    }
    let started = Instant::now();
    let studio = DiffusionStudio::load()?;
    println!("loaded {} in {:.1?}", studio.name(), started.elapsed());

    let source = tessera_index::decode::open(std::path::Path::new(&photo))?;
    for style in studio.styles() {
        if !asked.is_empty() && !asked.iter().any(|a| a == style.name) {
            continue;
        }
        let started = Instant::now();
        let made = studio.make(
            &source,
            &StudioOp::Stylize {
                style: style.name.into(),
            },
        )?;
        let path = out.join(format!("{}.jpg", style.name));
        made.image.save(&path)?;
        println!(
            "{:<12} {}x{} generated={} in {:.1?} -> {}",
            style.name,
            made.image.width(),
            made.image.height(),
            made.generated,
            started.elapsed(),
            path.display()
        );
    }
    // More room, painted: `expand:16:9` among the styles asked for.
    for ask in asked.iter().filter_map(|a| a.strip_prefix("expand:")) {
        let (w, h) = ask.split_once(':').ok_or("expand:W:H")?;
        let started = Instant::now();
        let made = studio.make(
            &source,
            &StudioOp::Expand {
                width: w.parse()?,
                height: h.parse()?,
            },
        )?;
        let path = out.join(format!("expand-{w}x{h}.jpg"));
        made.image.save(&path)?;
        println!(
            "expand {w}:{h}  {}x{} generated={} in {:.1?} -> {}",
            made.image.width(),
            made.image.height(),
            made.generated,
            started.elapsed(),
            path.display()
        );
    }
    Ok(())
}
