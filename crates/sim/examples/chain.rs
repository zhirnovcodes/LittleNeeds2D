//! Runs a chain file (spec 12.1): cases one after another, each with its own input or search. JSON lines only: one
//! line per case as it ends, then a last line with the chain folder. `loops: 0` in the file repeats until it is closed. A failing case is logged and the chain goes on.
//! Output: runs/user/<date>/<time>/ for the chain (chain.json) and one such folder per case run.
//!
//! cargo run -p sim --release --example chain -- crates/sim/chains/pond.ron [--runs-dir DIR]

use std::path::PathBuf;

use sim::chain::{load_chain, run_chain};
use sim::report::{data_dir, default_runs_dir};
use sim::scenario::SimError;

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{}", serde_json::json!({ "error": e.0 }));
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), SimError> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut file = None;
    let mut runs_dir = default_runs_dir();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--runs-dir" => {
                let v = argv.get(i + 1).ok_or_else(|| SimError("--runs-dir needs a value".into()))?;
                runs_dir = PathBuf::from(v);
                i += 2;
            }
            other if !other.starts_with("--") && file.is_none() => {
                file = Some(PathBuf::from(other));
                i += 1;
            }
            other => return Err(SimError(format!("unknown argument {other}"))),
        }
    }
    // No file: the default chain (chains/pond.ron in the data folder), so the program runs on a double-click.
    let file = file.unwrap_or_else(|| data_dir().join("chains").join("pond.ron"));
    let chain = load_chain(&file)?;
    let dir = file.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));

    // The plan first, then a progress line every 30 sim seconds of the running case, then one line per finished case.
    let names: Vec<&str> = chain.cases.iter().map(|c| c.name.as_str()).collect();
    println!("{}", serde_json::json!({ "chain": chain.name, "cases": names, "loops": chain.loops, "runs_dir": runs_dir.display().to_string() }));
    let mut quiet = |line: &str| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
        let Some(t) = v.get("t").and_then(|t| t.as_f64()) else { return };
        if t > 0.0 && (t as u64) % 30 == 0 {
            let alive: u64 = v.get("pop").and_then(|p| p.as_object()).map(|p| p.values().filter_map(|n| n.as_u64()).sum()).unwrap_or(0);
            println!("{}", serde_json::json!({ "progress_s": t, "alive": alive }));
        }
    };
    let mut print_case = |c: &sim::chain::CaseResult| println!("{}", serde_json::to_string(c).unwrap_or_default());
    let out = run_chain(&chain, &dir, &runs_dir, &mut quiet, &mut print_case)?;
    let errors = out.cases.iter().filter(|c| c.status == "error").count();
    println!(
        "{}",
        serde_json::json!({ "chain": chain.name, "folder": out.folder.display().to_string(), "cases": out.cases.len(), "errors": errors })
    );
    Ok(())
}
