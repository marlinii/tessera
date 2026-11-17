//! Run a provider's app confined, with a private home, and print what it
//! says: `apps_probe <claude-code|codex> <home> <args…>`. For checking that
//! an app starts inside the sandbox; it asks the app nothing by itself.

use std::time::Duration;

use tessera_ai::apps::{confined, run, App};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [app, home, rest @ ..] = args.as_slice() else {
        return Err("usage: apps_probe <claude-code|codex> <home> <args…>".into());
    };
    let app = App::parse(app)?;
    let program = app.find().ok_or("not installed")?;
    let home = std::path::PathBuf::from(home);
    let dir = home.join("work");
    std::fs::create_dir_all(&dir)?;
    let env = match app {
        App::ClaudeCode => [("CLAUDE_CONFIG_DIR", home.clone().into())],
        App::Codex => [("CODEX_HOME", home.clone().into())],
    };
    let mut command = confined(&program, &home, &dir, &env).ok_or("no sandbox on this system")?;
    command.args(rest);
    let (ok, out, err) = run(command, Duration::from_secs(60))?;
    println!("ok={ok}\n--- out\n{out}\n--- err\n{err}");
    Ok(())
}
