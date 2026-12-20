//! Chains (spec 12.1): an ordered list of cases. Each case has its own input (an input.json, or a RON scenario plus
//! `set` overrides) or a whole search (a search file plus `set` overrides on the search file). Each case writes its
//! own run folder runs/user/<date>/<time>/, next to the chain's folder (chain.json). A failing case is recorded with its error and the chain goes on.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::input::load_any;
use crate::report::{folder_key, new_folder, now_local, now_stamp, RunDest};
use crate::runner::run_input;
use crate::scenario::{apply_overrides, parse_ron, parse_set, plain_option, SimError};
use crate::search::{load_search, run_search, SearchRun};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChainFile {
    pub name: String,
    /// How many times the whole list of cases runs. 0: again and again until the program is closed.
    pub loops: u32,
    pub cases: Vec<Case>,
}

impl Default for ChainFile {
    fn default() -> Self {
        Self { name: String::new(), loops: 1, cases: Vec::new() }
    }
}

/// One case: exactly one of `input` (a .json or .ron file) and `search` (a search file), both relative to the chain
/// file's folder. `set` holds overrides: on the scenario for an input, on the search file for a search.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    #[serde(default, deserialize_with = "plain_option")]
    pub input: Option<String>,
    #[serde(default, deserialize_with = "plain_option")]
    pub search: Option<String>,
    #[serde(default)]
    pub set: Vec<String>,
}

/// What one case produced: status "ok" or "error", its kind, its score (the run's score, or a search's best value),
/// its folder (relative to runs/) and the error text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaseResult {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub score: Option<f64>,
    pub folder: Option<String>,
    pub error: Option<String>,
    /// Why the run ended, in words (a single run only).
    pub ended: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ChainOutcome {
    pub folder: PathBuf,
    pub cases: Vec<CaseResult>,
}

/// Reads a chain file (RON). Only the chain itself is checked here; a case's files are read when it runs.
pub fn load_chain(path: &Path) -> Result<ChainFile, SimError> {
    let text = crate::scenario::read_text(path).map_err(|e| SimError(format!("{}: {e}", path.display())))?;
    let chain: ChainFile = parse_ron(&text, "chain").map_err(|e| SimError(format!("{}: {}", path.display(), e.0)))?;
    if !safe_name(&chain.name) {
        return Err(SimError(format!("{}: name \"{}\" must be letters, digits, '-' and '_' only", path.display(), chain.name)));
    }
    if chain.cases.is_empty() {
        return Err(SimError(format!("{}: cases is empty", path.display())));
    }
    Ok(chain)
}

/// A case name is also a folder name, so only letters, digits, '-' and '_' are allowed.
fn safe_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn resolve(dir: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() { path.to_path_buf() } else { dir.join(path) }
}

fn parse_sets(list: &[String]) -> Result<Vec<(String, String)>, SimError> {
    list.iter().map(|s| parse_set(s)).collect()
}

/// Runs every case in order. `chain_dir` is the folder of the chain file (relative paths are read from it).
/// `on_line` gets the live lines of the runs, `on_case` each case's result as it ends. chain.json is written after
/// every case. The list runs `loops` times (0: for ever). A pass in which every case fails ends the chain, so a broken
/// file can't loop for ever.
pub fn run_chain(
    chain: &ChainFile,
    chain_dir: &Path,
    runs_root: &Path,
    on_line: &mut dyn FnMut(&str),
    on_case: &mut dyn FnMut(&CaseResult),
) -> Result<ChainOutcome, SimError> {
    let stamp = now_stamp();
    // The chain's own folder (chain.json), named by its start time; every case's run is a folder next to it.
    let (folder, key) = new_folder(runs_root, &now_local())?;

    let mut results: Vec<CaseResult> = Vec::new();
    // Written now and after every case, so the chain's folder is never empty, even if the chain is stopped.
    write_chain_json(&folder, chain, &stamp, &results)?;
    for k in 0u64.. {
        if chain.loops > 0 && k >= chain.loops as u64 {
            break;
        }
        let from = results.len();
        for case in &chain.cases {
            let result = match run_case(case, chain_dir, runs_root, &key, &chain.name, on_line) {
                Ok(r) => r,
                Err(e) => CaseResult {
                    name: case.name.clone(),
                    kind: kind_of(case).to_string(),
                    status: "error".into(),
                    score: None,
                    folder: None,
                    error: Some(e.0),
                    ended: None,
                },
            };
            on_case(&result);
            results.push(result);
            write_chain_json(&folder, chain, &stamp, &results)?;
            crate::catalog::write_catalog(runs_root)?;
        }
        if results[from..].iter().all(|r| r.status == "error") {
            break;
        }
    }
    Ok(ChainOutcome { folder, cases: results })
}

fn kind_of(case: &Case) -> &'static str {
    match (&case.input, &case.search) {
        (Some(_), None) => "input",
        (None, Some(_)) => "search",
        _ => "invalid",
    }
}

fn run_case(
    case: &Case,
    chain_dir: &Path,
    runs_root: &Path,
    chain_key: &str,
    chain_name: &str,
    on_line: &mut dyn FnMut(&str),
) -> Result<CaseResult, SimError> {
    if !safe_name(&case.name) {
        return Err(SimError(format!("case name \"{}\": use letters, digits, '-' and '_' only", case.name)));
    }
    let extra = vec![
        ("chain".to_string(), chain_key.to_string()),
        ("chain_name".to_string(), chain_name.to_string()),
        ("case".to_string(), case.name.clone()),
    ];
    match (&case.input, &case.search) {
        (Some(p), None) => {
            let mut input = load_any(&resolve(chain_dir, p))?;
            if !case.set.is_empty() {
                input.scenario = apply_overrides(&input.scenario, &parse_sets(&case.set)?)?;
            }
            let dest = RunDest { root: runs_root, extra };
            let out = run_input(&input, &case.name, Some(&dest), on_line)?;
            let case_key = out.folder.as_ref().map(|f| folder_key(runs_root, f));
            Ok(CaseResult {
                name: case.name.clone(),
                kind: "input".into(),
                status: "ok".into(),
                score: Some(out.score.total),
                folder: case_key,
                error: None,
                ended: Some(ended_text(&out.report)),
            })
        }
        (None, Some(p)) => {
            let loaded = load_search(&resolve(chain_dir, p), &parse_sets(&case.set)?)?;
            let sr = SearchRun {
                name: &case.name,
                loaded: &loaded,
                runs_root,
                extra,
            };
            let out = run_search(&sr, on_line, &mut |_| {})?;
            Ok(CaseResult {
                name: case.name.clone(),
                kind: "search".into(),
                status: "ok".into(),
                score: out.best.as_ref().map(|b| b.1),
                folder: Some(out.key),
                error: None,
                ended: None,
            })
        }
        _ => Err(SimError(format!("case \"{}\": give either input or search, not both or neither", case.name))),
    }
}

/// Why a run ended, for the window and chain.json.
fn ended_text(o: &crate::report::RunReport) -> String {
    match &o.stopped {
        Some(s) => format!("stopped by the watchdog at {:.0} of {:.0} sim s: {}", s.at_sim_s, o.requested_s, s.reason),
        None if o.ended_by == "extinction" => format!("all creatures died at {:.0} of {:.0} sim s", o.sim_s, o.requested_s),
        None => format!("ran all {:.0} sim s", o.requested_s),
    }
}

fn write_chain_json(folder: &Path, chain: &ChainFile, stamp: &str, results: &[CaseResult]) -> Result<(), SimError> {
    let doc: Value = serde_json::json!({
        "chain": chain.name,
        "stamp": stamp,
        "file": serde_json::to_value(chain).map_err(|e| SimError(e.to_string()))?,
        "cases": results,
    });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| SimError(e.to_string()))?;
    let p = folder.join("chain.json");
    std::fs::write(&p, text + "\n").map_err(|e| SimError(format!("{}: {e}", p.display())))
}
