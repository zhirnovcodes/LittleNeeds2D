//! Ranks the saved runs and writes runs/best.html and runs/best_scenario.ron. JSON lines only.
//!
//! cargo run -p sim --release --example best [-- --computer NAME --platform NAME] [-- --import run.zip] [--runs-dir DIR]

use std::path::PathBuf;

use sim::best::{import_zip, write_best};
use sim::report::default_runs_dir;
use sim::scenario::SimError;

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{}", serde_json::json!({ "error": e.0 }));
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), SimError> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut runs_dir = default_runs_dir();
    let mut platform = None;
    let mut computer = None;
    let mut import: Option<PathBuf> = None;
    let mut i = 0;
    while i < argv.len() {
        let value = argv.get(i + 1).cloned();
        let need = |v: Option<String>, flag: &str| v.ok_or_else(|| SimError(format!("{flag} needs a value")));
        match argv[i].as_str() {
            "--runs-dir" => runs_dir = PathBuf::from(need(value, "--runs-dir")?),
            "--platform" => platform = Some(need(value, "--platform")?),
            "--computer" => computer = Some(need(value, "--computer")?),
            "--import" => import = Some(PathBuf::from(need(value, "--import")?)),
            other => return Err(SimError(format!("unknown argument {other}"))),
        }
        i += 2;
    }
    if let Some(zip) = import {
        let folder = import_zip(&runs_dir, &zip)?;
        println!("{}", serde_json::json!({ "imported": folder.display().to_string() }));
    }
    let machine = match (platform, computer) {
        (Some(p), Some(c)) => Some((p, c)),
        (None, None) => None,
        _ => return Err(SimError("give both --platform and --computer, or neither".into())),
    };
    let catalog = sim::catalog::write_catalog(&runs_dir)?;
    println!("{}", serde_json::json!({ "catalog": catalog.display().to_string() }));
    let (html, ron) = write_best(&runs_dir, machine)?;
    println!(
        "{}",
        serde_json::json!({ "best": html.display().to_string(), "best_scenario": ron.map(|p| p.display().to_string()) })
    );
    Ok(())
}
