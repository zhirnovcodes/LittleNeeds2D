//! Ranking the saved runs: reads runs/index.csv, groups the rows by config_id, ranks by mean − 0.5 × std of the score
//! over the seeds, and writes runs/best.html and runs/best_scenario.ron. Also imports a run zip into runs/.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::html;
use crate::report::{append_index, index_row, read_index, Row, RunReport};
use crate::scenario::{Scenario, SimError};
use crate::score::Score;

/// Mean and sample standard deviation.
pub fn mean_std(xs: &[f64]) -> (f64, f64) {
    if xs.is_empty() {
        return (0.0, 0.0);
    }
    let m = xs.iter().sum::<f64>() / xs.len() as f64;
    if xs.len() < 2 {
        return (m, 0.0);
    }
    let v = xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / (xs.len() - 1) as f64;
    (m, v.sqrt())
}

fn num(row: &Row, key: &str) -> f64 {
    row.get(key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN)
}

/// One config's rows, with its statistics.
#[derive(Clone, Debug)]
pub struct Ranked {
    pub config_id: String,
    pub rows: Vec<Row>,
    pub mean: f64,
    pub std: f64,
    pub sim_mean: f64,
    pub sim_std: f64,
    pub part_means: Vec<(String, f64)>,
    pub best: Row,
}

impl Ranked {
    pub fn value(&self) -> f64 {
        self.mean - 0.5 * self.std
    }

    pub fn sim_value(&self) -> f64 {
        self.sim_mean - 0.5 * self.sim_std
    }
}

const PARTS: [&str; 5] = ["survival", "stability", "reproduction", "behaviour", "performance"];

/// Groups rows by config_id and computes the statistics. Rows with a NaN score are left out.
pub fn group(rows: &[Row]) -> Vec<Ranked> {
    let mut by: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for r in rows {
        if let Some(id) = r.get("config_id") {
            by.entry(id.clone()).or_default().push(r.clone());
        }
    }
    let mut out = Vec::new();
    for (id, rs) in by {
        let totals: Vec<f64> = rs.iter().map(|r| num(r, "score.total")).filter(|v| v.is_finite()).collect();
        let sims: Vec<f64> = rs.iter().map(|r| num(r, "score.sim_score")).filter(|v| v.is_finite()).collect();
        if totals.is_empty() {
            continue;
        }
        let (mean, std) = mean_std(&totals);
        let (sim_mean, sim_std) = mean_std(&sims);
        let part_means = PARTS
            .iter()
            .map(|p| {
                let vs: Vec<f64> = rs.iter().map(|r| num(r, &format!("score.parts.{p}"))).filter(|v| v.is_finite()).collect();
                (p.to_string(), mean_std(&vs).0)
            })
            .collect();
        let best = rs
            .iter()
            .filter(|r| num(r, "score.total").is_finite())
            .max_by(|a, b| num(a, "score.total").partial_cmp(&num(b, "score.total")).unwrap_or(std::cmp::Ordering::Equal))
            .cloned()
            .unwrap_or_default();
        out.push(Ranked { config_id: id, rows: rs, mean, std, sim_mean, sim_std, part_means, best });
    }
    out
}

/// Ranks by the full score (within one platform and computer).
pub fn rank(mut groups: Vec<Ranked>) -> Vec<Ranked> {
    groups.sort_by(|a, b| b.value().partial_cmp(&a.value()).unwrap_or(std::cmp::Ordering::Equal));
    groups
}

/// The machine a run was made on, from the most recent row (dates sort as text).
pub fn latest_machine(rows: &[Row]) -> Option<(String, String)> {
    rows.iter()
        .max_by(|a, b| a.get("date").cmp(&b.get("date")))
        .map(|r| (r.get("platform").cloned().unwrap_or_default(), r.get("computer").cloned().unwrap_or_default()))
}

/// Keeps the rows of one platform and computer.
pub fn on_machine(rows: &[Row], platform: &str, computer: &str) -> Vec<Row> {
    rows.iter()
        .filter(|r| r.get("platform").map(String::as_str) == Some(platform) && r.get("computer").map(String::as_str) == Some(computer))
        .cloned()
        .collect()
}

/// Input keys whose values differ between the configs (the swept knobs), world and creature keys first.
fn differing_keys(groups: &[Ranked]) -> Vec<String> {
    let mut keys: Vec<String> = groups
        .iter()
        .flat_map(|g| g.best.keys().filter(|k| k.starts_with("input.")).cloned())
        .collect();
    keys.sort();
    keys.dedup();
    let mut out: Vec<String> = keys
        .into_iter()
        .filter(|k| {
            let mut vals: Vec<&str> = groups.iter().map(|g| g.best.get(k).map(String::as_str).unwrap_or("")).collect();
            vals.sort();
            vals.dedup();
            vals.len() > 1
        })
        .collect();
    out.sort_by_key(|k| {
        let rank = if k.starts_with("input.world.") {
            0
        } else if k.starts_with("input.creatures.") {
            1
        } else {
            2
        };
        (rank, k.clone())
    });
    out
}

fn short(k: &str) -> &str {
    k.strip_prefix("input.").unwrap_or(k)
}

/// Writes runs/best.html and runs/best_scenario.ron. `machine` filters the full score ranking; None means the
/// machine of the most recent run. Returns the paths written.
pub fn write_best(runs_dir: &Path, machine: Option<(String, String)>) -> Result<(PathBuf, Option<PathBuf>), SimError> {
    let rows = read_index(runs_dir)?;
    if rows.is_empty() {
        return Err(SimError(format!("{}: no runs to rank yet", runs_dir.join("index.csv").display())));
    }
    let (platform, computer) = machine.or_else(|| latest_machine(&rows)).unwrap_or_default();
    let mine = on_machine(&rows, &platform, &computer);
    let ranking = rank(group(&mine));
    let sim_ranking = {
        let mut g = group(&rows);
        g.sort_by(|a, b| b.sim_value().partial_cmp(&a.sim_value()).unwrap_or(std::cmp::Ordering::Equal));
        g
    };

    let mut body = String::new();
    body.push_str(&format!(
        "<h1>Best start worlds</h1>\n<p class=\"mute\">Ranked on {} / {} ({} runs, {} configs). Rank value: mean score − 0.5 × std over the seeds.</p>\n",
        html::esc_text(&platform),
        html::esc_text(&computer),
        mine.len(),
        ranking.len()
    ));
    if ranking.is_empty() {
        body.push_str("<p>No runs on this machine.</p>\n");
    }
    let diffs = differing_keys(&ranking);

    let mut table = String::from("<h2>Ranking</h2>\n<table>\n<tr><th>#</th><th>config</th><th>runs</th><th>seeds</th><th>score</th><th>survival</th><th>stability</th><th>reproduction</th><th>behaviour</th><th>performance</th>");
    for k in &diffs {
        table.push_str(&format!("<th>{}</th>", html::esc_text(short(k))));
    }
    table.push_str("</tr>\n");
    for (i, g) in ranking.iter().enumerate() {
        let seeds: Vec<String> = g.rows.iter().map(|r| r.get("god_seed").cloned().unwrap_or_default()).collect();
        table.push_str(&format!(
            "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{:.1} ± {:.1}</td>",
            i + 1,
            html::esc_text(&g.config_id),
            g.rows.len(),
            html::esc_text(&seeds.join(", ")),
            g.mean,
            g.std
        ));
        for (_, v) in &g.part_means {
            table.push_str(&format!("<td class=\"n\">{:.2}</td>", v));
        }
        for k in &diffs {
            let v = g.best.get(k).cloned().unwrap_or_default();
            table.push_str(&format!("<td>{}</td>", html::esc_text(&v)));
        }
        table.push_str("</tr>\n");
    }
    table.push_str("</table>\n");
    body.push_str(&table);

    if let Some(best) = ranking.first() {
        let folder = best.best.get("folder").cloned().unwrap_or_default();
        body.push_str(&format!(
            "<h2>Best config: {}</h2>\n<p>Best run: <a href=\"{}/report.html\">{}</a> (score {:.1}). Its scenario is saved as <code>best_scenario.ron</code>.</p>\n",
            html::esc_text(&best.config_id),
            html::esc_text(&folder),
            html::esc_text(&folder),
            num(&best.best, "score.total")
        ));
        let input_rows: Vec<(String, String)> = best
            .best
            .iter()
            .filter(|(k, _)| k.starts_with("input."))
            .map(|(k, v)| (short(k).to_string(), v.clone()))
            .collect();
        body.push_str(&html::table_rows("Best config input", &input_rows));
    }

    let mut sim = String::from("<h2>Sim score ranking (all machines, no performance)</h2>\n<table>\n<tr><th>#</th><th>config</th><th>runs</th><th>machines</th><th>sim score</th></tr>\n");
    for (i, g) in sim_ranking.iter().enumerate() {
        let machines: std::collections::BTreeSet<String> = g
            .rows
            .iter()
            .map(|r| format!("{} / {}", r.get("platform").cloned().unwrap_or_default(), r.get("computer").cloned().unwrap_or_default()))
            .collect();
        let machines: Vec<String> = machines.into_iter().collect();
        sim.push_str(&format!(
            "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{:.1} ± {:.1}</td></tr>\n",
            i + 1,
            html::esc_text(&g.config_id),
            g.rows.len(),
            html::esc_text(&machines.join("; ")),
            g.sim_mean,
            g.sim_std
        ));
    }
    sim.push_str("</table>\n");
    body.push_str(&sim);

    for key in &diffs {
        let mut by_value: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for g in &ranking {
            let v = g.best.get(key).cloned().unwrap_or_default();
            by_value.entry(v).or_default().push(g.mean);
        }
        let items: Vec<(String, f64)> = by_value.iter().map(|(v, xs)| (v.clone(), mean_std(xs).0 / 100.0)).collect();
        body.push_str(&html::bars(&format!("Mean score by {}", short(key)), &items));
    }

    let page = html::page("best start worlds", &body);
    let html_path = runs_dir.join("best.html");
    std::fs::write(&html_path, page).map_err(|e| SimError(format!("{}: {e}", html_path.display())))?;

    let mut ron_path = None;
    if let Some(best) = ranking.first() {
        let folder = best.best.get("folder").cloned().unwrap_or_default();
        let src = runs_dir.join(&folder).join("scenario.ron");
        let text = crate::scenario::read_text(&src).map_err(|e| SimError(format!("{}: {e}", src.display())))?;
        let dst = runs_dir.join("best_scenario.ron");
        std::fs::write(&dst, text).map_err(|e| SimError(format!("{}: {e}", dst.display())))?;
        ron_path = Some(dst);
    }
    Ok((html_path, ron_path))
}

/// The four files of a run zip, unpacked into a new run folder runs/<date>/<time>/ (the import time), with its row
/// added to index.csv (its date column is the import time too).
pub fn import_zip(runs_dir: &Path, zip_path: &Path) -> Result<PathBuf, SimError> {
    let file = std::fs::File::open(zip_path).map_err(|e| SimError(format!("{}: {e}", zip_path.display())))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| SimError(format!("{}: {e}", zip_path.display())))?;
    let at = crate::report::now_local();
    let (folder, key) = crate::report::new_folder(runs_dir, &at)?;
    let mut report_text = None;
    for name in ["report.json", "scenario.ron", "metrics.jsonl", "report.html"] {
        let mut entry = archive.by_name(name).map_err(|e| SimError(format!("{}: {name}: {e}", zip_path.display())))?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).map_err(|e| SimError(e.to_string()))?;
        if name == "report.json" {
            report_text = Some(String::from_utf8_lossy(&buf).to_string());
        }
        let p = folder.join(name);
        let mut out = std::fs::File::create(&p).map_err(|e| SimError(format!("{}: {e}", p.display())))?;
        out.write_all(&buf).map_err(|e| SimError(e.to_string()))?;
    }
    let text = report_text.ok_or_else(|| SimError(format!("{}: no report.json", zip_path.display())))?;
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| SimError(format!("report.json: {e}")))?;
    let input: Scenario = serde_json::from_value(doc["input"].clone()).map_err(|e| SimError(format!("report.json input: {e}")))?;
    let output: RunReport = serde_json::from_value(doc["output"].clone()).map_err(|e| SimError(format!("report.json output: {e}")))?;
    let score: Score = serde_json::from_value(doc["score"].clone()).map_err(|e| SimError(format!("report.json score: {e}")))?;
    let mut row = index_row(&input, &output, &score, &key, &crate::report::date_cell(&at));
    let stem = zip_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    row.insert("label".into(), format!("imported {stem}"));
    append_index(runs_dir, row)?;
    crate::catalog::write_catalog(runs_dir)?;
    Ok(folder)
}
