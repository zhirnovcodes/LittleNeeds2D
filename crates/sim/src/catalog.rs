//! catalog.html: the master page of a runs folder (runs/user/catalog.html). A calendar to pick a day or a range (none:
//! every run), a sortable table of the runs (time, score, life lasted), and the picked run's report.html below. The
//! page is static: the run list is embedded in it, so it is rewritten after every run from index.csv.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::report::{read_index, with_index_lock, Row};
use crate::scenario::SimError;

const TEMPLATE: &str = include_str!("catalog.html");

fn num(row: &Row, key: &str) -> Value {
    row.get(key).and_then(|v| v.parse::<f64>().ok()).map(|v| json!(v)).unwrap_or(Value::Null)
}

fn text<'a>(row: &'a Row, key: &str) -> &'a str {
    row.get(key).map(|s| s.as_str()).unwrap_or("")
}

/// The run's sim version; rows written before the version column are 0.0.0.
fn version(row: &Row) -> &str {
    match text(row, "version") {
        "" => "0.0.0",
        v => v,
    }
}

/// A folder key whose folder holds `file` (a search's or chain's own folder), else None.
fn summary_key(root: &Path, key: &str, file: &str) -> Value {
    if !key.is_empty() && root.join(key).join(file).is_file() { json!(key) } else { Value::Null }
}

/// One run of the page: folder key, date, time, label, score, life lasted (sim s), wall time (s), sim time run, sim time planned, population, births, ended by,
/// and the search's / chain's own folder when it has one.
fn entry(root: &Path, row: &Row) -> Option<Value> {
    let k = text(row, "folder");
    if k.is_empty() || !root.join(k).join("report.html").is_file() {
        return None;
    }
    let date = text(row, "date");
    let (d, t) = date.split_once(' ').unwrap_or((date, ""));
    let mut label = text(row, "label").to_string();
    if label.is_empty() {
        label = match (text(row, "search_name"), text(row, "case")) {
            (s, _) if !s.is_empty() => format!("{s} cand{:0>3}", text(row, "candidate")),
            (_, c) if !c.is_empty() => c.to_string(),
            _ => "run".into(),
        };
    }
    let pop = match (text(row, "out.population.start"), text(row, "out.population.end")) {
        ("", _) | (_, "") => String::new(),
        (a, b) => format!("{a} → {b}"),
    };
    Some(json!({
        "k": k,
        "v": version(row),
        "d": d,
        "t": t.replace('-', ":"),
        "label": label,
        "score": num(row, "score.total"),
        "life": num(row, "out.life_lasted_s"),
        "wall": num(row, "out.wall_s"),
        "ran": num(row, "out.sim_s"),
        "plan": num(row, "out.requested_s"),
        "pop": pop,
        "births": num(row, "out.kids.births"),
        "end": text(row, "out.ended_by"),
        "search": summary_key(root, text(row, "search"), "search.html"),
        "chain": summary_key(root, text(row, "chain"), "chain.json"),
    }))
}

/// Writes root/catalog.html from root/index.csv. Rows whose folder is gone are left out.
pub fn write_catalog(root: &Path) -> Result<PathBuf, SimError> {
    with_index_lock(root, || {
        let runs: Vec<Value> = read_index(root)?.iter().filter_map(|r| entry(root, r)).collect();
        let data = serde_json::to_string(&runs).map_err(|e| SimError(e.to_string()))?.replace("</", "<\\/");
        let html = TEMPLATE.replace("/*RUNS_JSON*/[]", &data);
        let p = root.join("catalog.html");
        std::fs::write(&p, html).map_err(|e| SimError(format!("{}: {e}", p.display())))?;
        Ok(p)
    })
}
