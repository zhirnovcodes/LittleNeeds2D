//! One run, or a sweep, of a scenario (.ron) or input (.json). Prints JSON lines only: the config, one metrics line per
//! sim second, and a last line with the run folder and the score.
//!
//! cargo run -p sim --release --example run -- scenarios/pond.ron [--set run.seconds=60] [--set key=value ...]
//!     [--sweep world.rocks.spread=0.02,0.04 ...] [--repeat 3] [--print-order] [--runs-dir DIR]
//!     [--export input.json]     write the input as input.json (species inlined) and stop; no run

use std::path::PathBuf;

use sim::input::{load_any, save_input, species_for, Input};
use sim::report::{default_runs_dir, RunDest};
use sim::runner::{build_app, expand_sweep, run_input, system_order};
use sim::scenario::{apply_overrides, parse_set, SimError};

struct Args {
    scenario: PathBuf,
    sets: Vec<(String, String)>,
    sweeps: Vec<(String, Vec<String>)>,
    repeat: u32,
    print_order: bool,
    runs_dir: PathBuf,
    export: Option<PathBuf>,
}

fn parse_args() -> Result<Args, SimError> {
    let mut a = Args {
        scenario: PathBuf::new(),
        sets: Vec::new(),
        sweeps: Vec::new(),
        repeat: 1,
        print_order: false,
        runs_dir: default_runs_dir(),
        export: None,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let mut have_scenario = false;
    while i < argv.len() {
        let arg = argv[i].as_str();
        let value = |i: usize| -> Result<String, SimError> {
            argv.get(i + 1).cloned().ok_or_else(|| SimError(format!("{arg} needs a value")))
        };
        match arg {
            "--set" => {
                a.sets.push(parse_set(&value(i)?)?);
                i += 2;
            }
            "--sweep" => {
                let text = value(i)?;
                let (k, vs) = text.split_once('=').ok_or_else(|| SimError(format!("--sweep {text}: expected key=a,b,c")))?;
                a.sweeps.push((k.trim().to_string(), vs.split(',').map(|v| v.trim().to_string()).collect()));
                i += 2;
            }
            "--repeat" => {
                a.repeat = value(i)?.parse().map_err(|_| SimError("--repeat takes a whole number".into()))?;
                i += 2;
            }
            "--runs-dir" => {
                a.runs_dir = PathBuf::from(value(i)?);
                i += 2;
            }
            "--export" => {
                a.export = Some(PathBuf::from(value(i)?));
                i += 2;
            }
            "--print-order" => {
                a.print_order = true;
                i += 1;
            }
            other if !other.starts_with("--") && !have_scenario => {
                a.scenario = PathBuf::from(other);
                have_scenario = true;
                i += 1;
            }
            other => return Err(SimError(format!("unknown argument {other}"))),
        }
    }
    if !have_scenario {
        return Err(SimError("usage: run <scenario.ron|input.json> [--set group.key=value] [--sweep key=a,b] [--repeat n] [--export input.json]".into()));
    }
    Ok(a)
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("{}", serde_json::json!({ "error": e.0 }));
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), SimError> {
    let a = parse_args()?;
    let loaded = load_any(&a.scenario)?;
    let base = if a.sets.is_empty() {
        loaded
    } else {
        Input { scenario: apply_overrides(&loaded.scenario, &a.sets)?, species: loaded.species }
    };
    let label = a.scenario.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "run".into());

    if let Some(path) = &a.export {
        let s = base.scenario.prepare();
        s.validate()?;
        save_input(path, &s, &species_for(&base)?)?;
        println!("{}", serde_json::json!({ "exported": path.display().to_string() }));
        return Ok(());
    }

    if a.print_order {
        let mut app = build_app(&base.scenario.prepare(), base.species.as_ref())?;
        println!("{}", serde_json::json!({ "order": system_order(&mut app) }));
        return Ok(());
    }

    let configs = if a.sweeps.is_empty() && a.repeat <= 1 {
        vec![base.scenario.clone()]
    } else {
        expand_sweep(&base.scenario, &a.sweeps, a.repeat)?
    };
    let dest = RunDest { root: &a.runs_dir, extra: Vec::new() };
    for cfg in configs {
        let input = Input { scenario: cfg, species: base.species.clone() };
        let mut print = |line: &str| println!("{line}");
        let out = run_input(&input, &label, Some(&dest), &mut print)?;
        let folder = out.folder.as_ref().map(|p| p.join("report.json").display().to_string()).unwrap_or_default();
        println!("{}", serde_json::json!({ "report": folder, "score": out.score.total }));
    }
    Ok(())
}
