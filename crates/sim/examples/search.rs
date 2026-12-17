//! Runs a search file (spec 12.2). JSON lines only: one line per candidate, then a last line with the folder.
//! Output: runs/user/<date>/<time>/ for the search (search.json, search.html, the best input.json) and one such
//! folder per run.
//!
//! cargo run -p sim --release --example search                     (no file: the built-in searches/auto.ron,
//!                                                                    random start, a new time-based seed each launch)
//! cargo run -p sim --release --example search -- [search.ron] [--seed N] [--runs N] [--seconds S]
//!     [--set key=value ...] [--runs-dir DIR]

use std::path::PathBuf;

use sim::report::default_runs_dir;
use sim::scenario::{parse_set, SimError};
use sim::search::{candidate_line, load_search, run_search, SearchRun};

struct Args {
    file: PathBuf,
    builtin: bool,
    seed: Option<u64>,
    sets: Vec<(String, String)>,
    runs_dir: PathBuf,
}

fn parse_args() -> Result<Args, SimError> {
    let mut file = None;
    let mut sets = Vec::new();
    let mut runs_dir = default_runs_dir();
    let mut seed = None;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        let value = argv.get(i + 1).cloned();
        match arg {
            "--set" => {
                let v = value.ok_or_else(|| SimError("--set needs a value".into()))?;
                sets.push(parse_set(&v)?);
                i += 2;
            }
            "--seed" => {
                let v = value.ok_or_else(|| SimError("--seed needs a number".into()))?;
                seed = Some(v.parse::<u64>().map_err(|_| SimError(format!("--seed {v}: not a number")))?);
                sets.push(("seed".into(), v));
                i += 2;
            }
            "--runs" => {
                let v = value.ok_or_else(|| SimError("--runs needs a number".into()))?;
                sets.push(("runs".into(), v));
                i += 2;
            }
            "--seconds" => {
                let v = value.ok_or_else(|| SimError("--seconds needs a number".into()))?;
                v.parse::<f64>().map_err(|_| SimError(format!("--seconds {v}: not a number")))?;
                sets.push(("base_set".into(), format!("[\"run.seconds={v}\"]")));
                i += 2;
            }
            "--runs-dir" => {
                runs_dir = PathBuf::from(value.ok_or_else(|| SimError("--runs-dir needs a value".into()))?);
                i += 2;
            }
            other if !other.starts_with("--") && file.is_none() => {
                file = Some(PathBuf::from(other));
                i += 1;
            }
            other => return Err(SimError(format!("unknown argument {other}"))),
        }
    }
    let builtin = file.is_none();
    let file = file.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("searches").join("auto.ron"));
    Ok(Args { file, builtin, seed, sets, runs_dir })
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{}", serde_json::json!({ "error": e.0 }));
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), SimError> {
    let mut a = parse_args()?;
    // The built-in search draws a new sequence every launch unless --seed is given.
    if a.builtin && a.seed.is_none() {
        a.sets.push(("seed".into(), sim::scenario::time_seed().to_string()));
    }
    let loaded = load_search(&a.file, &a.sets)?;
    let name = a.file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "search".into());
    let sr = SearchRun { name: &name, loaded: &loaded, runs_root: &a.runs_dir, extra: Vec::new() };

    // The runs' live lines go to their metrics.jsonl; this output is one line per candidate.
    let mut quiet = |_: &str| {};
    let mut print_candidate = |c: &sim::search::Candidate| println!("{}", candidate_line(&name, &loaded.space, c));
    let out = run_search(&sr, &mut quiet, &mut print_candidate)?;
    println!(
        "{}",
        serde_json::json!({
            "search": name,
            "folder": out.dir.display().to_string(),
            "candidates": out.candidates.len(),
            "seed": loaded.file.seed,
            "best": out.best.as_ref().map(|b| b.1),
        })
    );
    Ok(())
}
