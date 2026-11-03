//! Run the real face pass over some photos and compare everyone found.
//!
//! `cargo run --release -p tessera-ai --features faces --example face_demo -- a.jpg b.jpg …`
//!
//! Prints each face's box, then the cosine similarity of every pair of faces
//! across all the photos — the numbers the clustering threshold is set from.
use std::path::Path;
use std::time::Instant;

use tessera_ai::{FaceDetector, YunetSfaceDetector};

fn main() {
    let t = Instant::now();
    let detector = YunetSfaceDetector::load().expect("load models");
    println!("models loaded in {:?}", t.elapsed());
    let mut all: Vec<(String, Vec<f32>)> = Vec::new();
    for path in std::env::args().skip(1) {
        let image = tessera_index::decode::open(Path::new(&path)).expect("decode");
        let t = Instant::now();
        let faces = detector.detect(Path::new(&path), &image).expect("detect");
        let name = Path::new(&path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        println!(
            "{name}: {} faces in {:?} ({}x{})",
            faces.len(),
            t.elapsed(),
            image.width(),
            image.height()
        );
        for (i, f) in faces.into_iter().enumerate() {
            println!("  #{i} {}", f.bbox);
            all.push((format!("{name}#{i}"), f.embedding));
        }
    }
    let mut pairs = Vec::new();
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            let dot: f32 = all[i].1.iter().zip(&all[j].1).map(|(a, b)| a * b).sum();
            pairs.push((dot, &all[i].0, &all[j].0));
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (s, a, b) in pairs.iter().take(40) {
        println!("{s:.3}  {a}  {b}");
    }
}
