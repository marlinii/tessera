//! Remove the location from real photos and check what is left.
//!
//! `cargo run -p tessera-index --example location_survey -- <photos> <out> [limit]`
//!
//! Reads every photo under `<photos>` (never writes there), removes where
//! it was taken, and checks: nothing in the result still says where; the
//! file is the same length; the pixels decode exactly as before. Each
//! result is written to `<out>` so another reader (exiftool) can look too.

use std::path::Path;

use tessera_index::location::{says_where, strip, Stripped};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (photos, out) = (Path::new(&args[1]), Path::new(&args[2]));
    let limit: usize = args
        .get(3)
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);
    std::fs::create_dir_all(out).unwrap();
    let (mut removed, mut nothing, mut unsure, mut pixels_differ, mut left) = (0, 0, 0, 0, 0);
    let files = walkdir::WalkDir::new(photos)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            let ext = e
                .path()
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            ["jpg", "jpeg", "heic", "png", "dng", "webp", "tif", "tiff"].contains(&ext.as_str())
        })
        .take(limit);
    for (n, entry) in files.enumerate() {
        let path = entry.path();
        let bytes = std::fs::read(path).unwrap();
        match strip(&bytes) {
            Ok(Stripped::Nothing) => nothing += 1,
            Ok(Stripped::Removed(after)) => {
                removed += 1;
                assert_eq!(after.len(), bytes.len());
                if let Some(what) = says_where(&after) {
                    left += 1;
                    eprintln!("still says where: {} ({what})", path.display());
                }
                let decode = |b: &[u8]| {
                    tessera_index::decode::from_bytes(path, b)
                        .ok()
                        .map(|i| i.to_rgb8().into_raw())
                };
                if let (Some(a), Some(b)) = (decode(&bytes), decode(&after)) {
                    if a != b {
                        pixels_differ += 1;
                        eprintln!("pixels differ: {}", path.display());
                    }
                }
                let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("bin");
                std::fs::write(out.join(format!("{n:05}.{ext}")), &after).unwrap();
            }
            Err(why) => {
                unsure += 1;
                eprintln!("unsure: {} ({why})", path.display());
            }
        }
    }
    println!(
        "removed {removed}, said nothing {nothing}, unsure {unsure}; still saying where {left}; pixels differ {pixels_differ}"
    );
}
