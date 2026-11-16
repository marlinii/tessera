//! Ask a service brain about a photo: where it runs, the test card, then a
//! description, the text and tags of one photo.
//!
//! `cargo run --release --example service_demo -p tessera-ai -- openai http://127.0.0.1:8080/v1 <model> [photo]`
//! An API key, if the service needs one, is read from `TESSERA_SERVICE_KEY`.
//!
//! A service that runs off this computer is only asked anything with
//! `--send-off-this-computer` — the same rule the library keeps.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use tessera_ai::service::locate;
use tessera_ai::{
    Captioner, ObjectDetector, OcrReader, Service, ServiceCaptioner, ServiceReader, ServiceTagger,
};
use tessera_core::ServiceApi;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let allowed = args.iter().any(|a| a == "--send-off-this-computer");
    args.retain(|a| a != "--send-off-this-computer");
    let [api, endpoint, model, rest @ ..] = args.as_slice() else {
        return Err("usage: service_demo <openai|anthropic> <endpoint> <model> [photo]".into());
    };
    let api = ServiceApi::parse(api)?;
    let (locality, destination) = locate(api, endpoint, model);
    println!("runs: {locality:?} — photos would go to {destination}");
    if locality.leaves() && !allowed {
        println!("not asking: that is off this computer (add --send-off-this-computer)");
        return Ok(());
    }
    let key = std::env::var("TESSERA_SERVICE_KEY")
        .ok()
        .map(zeroize::Zeroizing::new);
    let service = Arc::new(Service::new(api, endpoint, model, key)?);

    let t = Instant::now();
    println!("test card: {:?} ({:.1?})", service.test()?, t.elapsed());

    if let Some(photo) = rest.first() {
        let image = tessera_index::decode::open(Path::new(photo))?;
        let t = Instant::now();
        println!(
            "described: {:?} ({:.1?})",
            ServiceCaptioner(service.clone()).caption(&image)?,
            t.elapsed()
        );
        let t = Instant::now();
        let lines = ServiceReader(service.clone()).read_text(Path::new(photo), &image)?;
        println!("text ({:.1?}):", t.elapsed());
        for line in lines {
            println!("  {}", line.text);
        }
        let t = Instant::now();
        let tags = ServiceTagger::new(service).detect(Path::new(photo), &image)?;
        let tags: Vec<String> = tags.into_iter().map(|t| t.tag).collect();
        println!("tags: {tags:?} ({:.1?})", t.elapsed());
    }
    Ok(())
}
