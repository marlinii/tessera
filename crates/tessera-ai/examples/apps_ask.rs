//! Send Tessera's red-and-blue test card through a provider's app, confined
//! as every question is: `apps_ask <claude-code|codex> <home>`. Spends a
//! little of the plan signed in under `home`.

use std::time::Instant;

use tessera_ai::apps::App;
use tessera_ai::Service;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [app, home] = args.as_slice() else {
        return Err("usage: apps_ask <claude-code|codex> <home>".into());
    };
    let app = App::parse(app)?;
    let program = app.find().ok_or("not installed")?;
    let home = std::path::PathBuf::from(home);
    println!("signed in with: {}", app.signed_in(&program, &home)?);
    let started = Instant::now();
    let answer = Service::through(app, program, home, "").test()?;
    println!("answered in {:.1?}: {answer:?}", started.elapsed());
    Ok(())
}
