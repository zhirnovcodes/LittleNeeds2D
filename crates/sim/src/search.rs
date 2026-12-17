//! Auto-search (spec 12.2): pseudo-random settings that adapt to the score. A search file names a base input and a
//! search space (knobs on a grid). Each candidate is the base with a few knobs set. The loop is random-restart hill
//! climbing: below good_score the next candidate is random, at or above it a nudge of the best so far. A setup whose
//! config was already run is drawn again (20 tries at most). The loop takes an injectable runner, so the rule can be
//! tested with a stub (I14).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use ln_core::SimRng;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::best::mean_std;
use crate::html;
use crate::input::{load_any, save_input, Input};
use crate::report::{config_id, RunDest};
use crate::runner::run_input;
use crate::scenario::{apply_json_sets, apply_overrides, parse_ron, plain_option, Scenario, SimError};

/// Redraws allowed for a setup whose config was already run, before the candidate is skipped.
pub const REDRAW_TRIES: u32 = 20;

/// The search file as written (RON). Every key has a default except `base` and `space`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchFile {
    /// Input file (RON scenario or input.json), relative to the search file's folder.
    pub base: String,
    /// Overrides applied to the base before the search (group.key=value), e.g. a shorter run.seconds.
    pub base_set: Vec<String>,
    /// Search RNG seed: the same seed proposes the same sequence of setups.
    pub seed: u64,
    /// Budget: candidates tried.
    pub runs: u32,
    /// God seeds per candidate. A candidate's value is the mean − 0.5 × std over them.
    pub repeat: u32,
    /// Below this: randomise. At or above: nudge the best.
    pub good_score: f64,
    /// A random setup changes at most this many knobs from the base.
    pub random_knobs: u32,
    /// A nudge changes at most this many knobs ...
    pub nudge_knobs: u32,
    /// ... by at most this many grid steps.
    pub nudge_steps: u32,
    /// Rank by the score without performance (for comparing machines).
    pub use_sim_score: bool,
    /// true: the first candidate is a random setup instead of the base.
    pub start_random: bool,
    pub space: Vec<KnobFile>,
}

impl Default for SearchFile {
    fn default() -> Self {
        Self {
            base: String::new(),
            base_set: Vec::new(),
            seed: 1,
            runs: 40,
            repeat: 2,
            good_score: 60.0,
            random_knobs: 4,
            nudge_knobs: 2,
            nudge_steps: 1,
            use_sim_score: false,
            start_random: false,
            space: Vec::new(),
        }
    }
}

/// One knob as written: a range (min, max, step) or a list of values. Values are scenario values as text: numbers,
/// JSON arrays, or RON tuples such as "(2.0, 6.0)".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnobFile {
    pub key: String,
    #[serde(default, deserialize_with = "plain_option")]
    pub min: Option<f64>,
    #[serde(default, deserialize_with = "plain_option")]
    pub max: Option<f64>,
    #[serde(default, deserialize_with = "plain_option")]
    pub step: Option<f64>,
    #[serde(default, deserialize_with = "plain_option")]
    pub values: Option<Vec<String>>,
}

/// The allowed positions of one knob.
#[derive(Clone, Debug, PartialEq)]
pub enum Grid {
    /// min + i × step for i in 0..n.
    Range { min: f64, step: f64, n: usize },
    /// The listed values, as text.
    Values(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Knob {
    pub key: String,
    pub grid: Grid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchSpace {
    pub knobs: Vec<Knob>,
}

/// Where the search's knobs sit: one grid index per knob, chosen by the search. A knob not in `picks` keeps the
/// base value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    pub picks: BTreeMap<usize, usize>,
}

impl Setup {
    /// The grid index of knob k in this setup, given the base index of every knob.
    pub fn current(&self, base_idx: &[usize], k: usize) -> usize {
        self.picks.get(&k).copied().unwrap_or(base_idx[k])
    }
}

/// How a candidate was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Base,
    Random,
    Nudge,
    /// No fresh config was found in REDRAW_TRIES draws: not run.
    Skipped,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Base => "base",
            Mode::Random => "random",
            Mode::Nudge => "nudge",
            Mode::Skipped => "skipped",
        }
    }
}

/// One candidate of the loop. value is None for a skipped one. best_so_far is the best value up to and including it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub index: usize,
    pub mode: Mode,
    pub setup: Setup,
    pub config_id: String,
    pub value: Option<f64>,
    pub best_so_far: Option<f64>,
}

/// Formats a number for an override: rounded to 9 decimals so grid sums print cleanly (0.1 + 0.2 is 0.3).
fn fmt_num(v: f64) -> String {
    let r = (v * 1e9).round() / 1e9;
    format!("{r}")
}

/// RON tuple text "(a, b)" becomes the JSON array "[a, b]"; other text is kept.
fn normalise(text: &str) -> String {
    let t = text.trim();
    if t.starts_with('(') && t.ends_with(')') {
        format!("[{}]", &t[1..t.len() - 1])
    } else {
        t.to_string()
    }
}

fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q)),
        _ => a == b,
    }
}

impl Knob {
    fn from_file(k: &KnobFile) -> Result<Knob, SimError> {
        let key = k.key.trim().to_string();
        if key.is_empty() {
            return Err(SimError("search space: a knob has an empty key".into()));
        }
        let ranged = k.min.is_some() || k.max.is_some() || k.step.is_some();
        match (&k.values, ranged) {
            (Some(_), true) => Err(SimError(format!("space {key}: give either values or min, max and step, not both"))),
            (Some(vs), false) => {
                if vs.is_empty() {
                    return Err(SimError(format!("space {key}: values is empty")));
                }
                Ok(Knob { key, grid: Grid::Values(vs.iter().map(|v| normalise(v)).collect()) })
            }
            (None, _) => {
                let (Some(min), Some(max), Some(step)) = (k.min, k.max, k.step) else {
                    return Err(SimError(format!("space {key}: needs min, max and step (or values)")));
                };
                if !(min.is_finite() && max.is_finite() && step.is_finite() && step > 0.0 && max >= min) {
                    return Err(SimError(format!("space {key}: needs step > 0 and min <= max (got {min}, {max}, {step})")));
                }
                let n = ((max - min) / step + 1e-9).floor() as usize + 1;
                if n > 100_000 {
                    return Err(SimError(format!("space {key}: {n} grid values is too many")));
                }
                Ok(Knob { key, grid: Grid::Range { min, step, n } })
            }
        }
    }

    /// Number of grid positions.
    pub fn len(&self) -> usize {
        match &self.grid {
            Grid::Range { n, .. } => *n,
            Grid::Values(v) => v.len(),
        }
    }

    /// The numeric value at a position (ranges only).
    pub fn number(&self, idx: usize) -> Option<f64> {
        match &self.grid {
            Grid::Range { min, step, .. } => Some(min + idx as f64 * step),
            Grid::Values(_) => None,
        }
    }

    /// The text given to --set for a position.
    pub fn text(&self, idx: usize) -> String {
        match &self.grid {
            Grid::Range { .. } => fmt_num(self.number(idx).unwrap_or(0.0)),
            Grid::Values(v) => v[idx].clone(),
        }
    }

    /// The grid position nearest the base value (or the matching value); 0 when there is none.
    pub fn index_of(&self, base: Option<&Value>) -> usize {
        let Some(base) = base else { return 0 };
        match &self.grid {
            Grid::Range { min, step, n } => match base.as_f64() {
                Some(x) => (((x - min) / step).round().max(0.0) as usize).min(n - 1),
                None => 0,
            },
            Grid::Values(vs) => vs
                .iter()
                .position(|t| serde_json::from_str::<Value>(t).map(|v| json_eq(&v, base)).unwrap_or(false))
                .unwrap_or(0),
        }
    }
}

impl SearchSpace {
    pub fn from_file(files: &[KnobFile]) -> Result<SearchSpace, SimError> {
        let mut knobs = Vec::new();
        for k in files {
            let knob = Knob::from_file(k)?;
            if knobs.iter().any(|o: &Knob| o.key == knob.key) {
                return Err(SimError(format!("space {}: the key is listed twice", knob.key)));
            }
            knobs.push(knob);
        }
        Ok(SearchSpace { knobs })
    }

    /// The base grid position of every knob, from the base scenario's values.
    pub fn base_indexes(&self, base: &Scenario) -> Result<Vec<usize>, SimError> {
        let v = serde_json::to_value(base).map_err(|e| SimError(e.to_string()))?;
        Ok(self.knobs.iter().map(|k| k.index_of(value_at(&v, &k.key))).collect())
    }
}

/// The JSON value at a dotted key (creatures by name). None when a key is missing.
pub fn value_at<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in key.split('.') {
        cur = match cur {
            Value::Object(m) => m.get(seg)?,
            Value::Array(items) => match seg.parse::<usize>() {
                Ok(n) => items.get(n)?,
                Err(_) => items.iter().find(|e| e.get("name").and_then(Value::as_str) == Some(seg))?,
            },
            _ => return None,
        };
    }
    Some(cur)
}

/// A shuffled list of 0..n (Fisher–Yates with the search RNG).
fn shuffled(n: usize, rng: &mut SimRng) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        let j = rng.range_u32(0, i as u32 + 1) as usize;
        order.swap(i, j);
    }
    order
}

/// How many knobs a draw changes: 1 to max, never more than the space has.
fn how_many(rng: &mut SimRng, max: u32, n_knobs: usize) -> usize {
    let count = 1 + rng.range_u32(0, max.max(1)) as usize;
    count.min(n_knobs)
}

/// A pseudo-random setup: 1 to max_knobs knobs, each at a random grid position. Every other knob keeps the base.
pub fn random_setup(space: &SearchSpace, rng: &mut SimRng, max_knobs: u32) -> Setup {
    let mut setup = Setup::default();
    if space.knobs.is_empty() {
        return setup;
    }
    let count = how_many(rng, max_knobs, space.knobs.len());
    for k in shuffled(space.knobs.len(), rng).into_iter().take(count) {
        let idx = rng.range_u32(0, space.knobs[k].len() as u32) as usize;
        setup.picks.insert(k, idx);
    }
    setup
}

/// A nudge of `from`: 1 to max_knobs knobs move by 1 to max_steps grid positions (kept inside the grid). Knobs not
/// in `from` start from their base position.
pub fn nudge(space: &SearchSpace, base_idx: &[usize], from: &Setup, rng: &mut SimRng, max_knobs: u32, max_steps: u32) -> Setup {
    let mut out = from.clone();
    if space.knobs.is_empty() {
        return out;
    }
    let count = how_many(rng, max_knobs, space.knobs.len());
    for k in shuffled(space.knobs.len(), rng).into_iter().take(count) {
        let n = space.knobs[k].len() as i64;
        let cur = from.current(base_idx, k) as i64;
        let steps = 1 + rng.range_u32(0, max_steps.max(1)) as i64;
        let dir = if rng.next_f32() < 0.5 { 1 } else { -1 };
        let mut new = (cur + dir * steps).clamp(0, n - 1);
        if new == cur {
            new = (cur - dir * steps).clamp(0, n - 1);
        }
        out.picks.insert(k, new as usize);
    }
    out
}

/// The overrides a setup means: key and value text for each knob it picks.
pub fn overrides(space: &SearchSpace, setup: &Setup) -> Vec<(String, String)> {
    setup.picks.iter().map(|(k, idx)| (space.knobs[*k].key.clone(), space.knobs[*k].text(*idx))).collect()
}

/// The base scenario with a setup applied and checked (unknown keys and out-of-range values are errors).
pub fn apply_setup(base: &Scenario, space: &SearchSpace, setup: &Setup) -> Result<Scenario, SimError> {
    apply_overrides(base, &overrides(space, setup))
}

fn draw(mode: Mode, space: &SearchSpace, base_idx: &[usize], best: &Option<(Setup, f64)>, rng: &mut SimRng, file: &SearchFile) -> Setup {
    match (mode, best) {
        (Mode::Nudge, Some((b, _))) => nudge(space, base_idx, b, rng, file.nudge_knobs, file.nudge_steps),
        _ => random_setup(space, rng, file.random_knobs),
    }
}

/// The search loop (spec 12.2). `runner` gets the candidate's config, its index and mode, and returns its value
/// (higher is better). `on_candidate` is told each candidate as it is made.
pub fn search_loop<R, L>(
    file: &SearchFile,
    space: &SearchSpace,
    base: &Scenario,
    base_idx: &[usize],
    mut runner: R,
    mut on_candidate: L,
) -> Result<Vec<Candidate>, SimError>
where
    R: FnMut(&Scenario, usize, Mode) -> Result<f64, SimError>,
    L: FnMut(&Candidate),
{
    let mut rng = SimRng::from_seed(file.seed);
    let mut seen: HashSet<String> = HashSet::new();
    let mut best: Option<(Setup, f64)> = None;
    let mut out = Vec::new();
    let (mut mode, mut current) = if file.start_random {
        (Mode::Random, random_setup(space, &mut rng, file.random_knobs))
    } else {
        (Mode::Base, Setup::default())
    };
    for i in 0..file.runs as usize {
        let mut redraws = 0;
        let (cfg, id) = loop {
            let cfg = apply_setup(base, space, &current)?;
            let id = config_id(&cfg);
            if !seen.contains(&id) {
                break (Some(cfg), id);
            }
            redraws += 1;
            if redraws > REDRAW_TRIES {
                break (None, id);
            }
            current = draw(mode, space, base_idx, &best, &mut rng, file);
        };
        let Some(cfg) = cfg else {
            let cand = Candidate { index: i, mode: Mode::Skipped, setup: current.clone(), config_id: id, value: None, best_so_far: best.as_ref().map(|b| b.1) };
            on_candidate(&cand);
            out.push(cand);
            mode = Mode::Random;
            current = random_setup(space, &mut rng, file.random_knobs);
            continue;
        };
        let v = runner(&cfg, i, mode)?;
        let v = if v.is_finite() { v } else { 0.0 };
        seen.insert(id.clone());
        if best.as_ref().map_or(true, |b| v > b.1) {
            best = Some((current.clone(), v));
        }
        let cand = Candidate {
            index: i,
            mode,
            setup: current.clone(),
            config_id: id,
            value: Some(v),
            best_so_far: best.as_ref().map(|b| b.1),
        };
        on_candidate(&cand);
        out.push(cand);
        if v < file.good_score {
            mode = Mode::Random;
            current = random_setup(space, &mut rng, file.random_knobs);
        } else {
            mode = Mode::Nudge;
            current = match &best {
                Some((b, _)) => nudge(space, base_idx, b, &mut rng, file.nudge_knobs, file.nudge_steps),
                None => random_setup(space, &mut rng, file.random_knobs),
            };
        }
    }
    Ok(out)
}

/// A search file read, with its base input (base_set applied) and space checked.
#[derive(Clone, Debug)]
pub struct LoadedSearch {
    pub file: SearchFile,
    pub space: SearchSpace,
    pub base: Input,
    pub base_idx: Vec<usize>,
}

/// Reads a search file. `sets` are --set overrides on the search file itself (applied before the checks), such as
/// runs=4. The base is read from the file's folder.
pub fn load_search(path: &Path, sets: &[(String, String)]) -> Result<LoadedSearch, SimError> {
    let text = crate::scenario::read_text(path).map_err(|e| SimError(format!("{}: {e}", path.display())))?;
    let mut file: SearchFile = parse_ron(&text, "search").map_err(|e| SimError(format!("{}: {}", path.display(), e.0)))?;
    if !sets.is_empty() {
        let mut v = serde_json::to_value(&file).map_err(|e| SimError(e.to_string()))?;
        apply_json_sets(&mut v, sets)?;
        file = serde_json::from_value(v).map_err(|e| SimError(format!("search file: {e}")))?;
    }
    check_file(&file)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let base_path = resolve(dir, &file.base);
    let input = load_any(&base_path).map_err(|e| SimError(format!("base: {}", e.0)))?;
    let scenario = if file.base_set.is_empty() {
        input.scenario
    } else {
        apply_overrides(&input.scenario, &parse_sets(&file.base_set)?)?
    };
    let base = Input { scenario, species: input.species };
    let space = SearchSpace::from_file(&file.space)?;
    for k in &space.knobs {
        // Every knob must name a real key: its first and last values must apply.
        for idx in [0, k.len() - 1] {
            apply_overrides(&base.scenario, &[(k.key.clone(), k.text(idx))])
                .map_err(|e| SimError(format!("space {}: {}", k.key, e.0)))?;
        }
    }
    let base_idx = space.base_indexes(&base.scenario)?;
    Ok(LoadedSearch { file, space, base, base_idx })
}

fn check_file(f: &SearchFile) -> Result<(), SimError> {
    if f.base.trim().is_empty() {
        return Err(SimError("search: base is empty".into()));
    }
    if f.space.is_empty() {
        return Err(SimError("search: space is empty; list at least one knob".into()));
    }
    if f.repeat < 1 {
        return Err(SimError("search: repeat must be at least 1".into()));
    }
    if f.random_knobs < 1 || f.nudge_knobs < 1 || f.nudge_steps < 1 {
        return Err(SimError("search: random_knobs, nudge_knobs and nudge_steps must be at least 1".into()));
    }
    if !f.good_score.is_finite() {
        return Err(SimError("search: good_score must be a number".into()));
    }
    Ok(())
}

fn parse_sets(list: &[String]) -> Result<Vec<(String, String)>, SimError> {
    list.iter().map(|s| crate::scenario::parse_set(s)).collect()
}

fn resolve(dir: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() { path.to_path_buf() } else { dir.join(path) }
}

/// Where one search writes: runs_root (its summary folder and every run go to runs_root/<date>/<time>/), and the
/// extra index columns of its runs (chain and case when it is a chain case).
pub struct SearchRun<'a> {
    pub name: &'a str,
    pub loaded: &'a LoadedSearch,
    pub runs_root: &'a Path,
    pub extra: Vec<(String, String)>,
}

/// The result of a search: its candidates and the best one (index, value, setup).
#[derive(Clone, Debug)]
pub struct SearchOutcome {
    /// The summary folder (search.json, search.html, input.json).
    pub dir: PathBuf,
    /// Its key under runs_root ("2026_12_12/12_55_28"), the search column of its runs in index.csv.
    pub key: String,
    pub candidates: Vec<Candidate>,
    pub best: Option<(usize, f64, Setup)>,
}

/// One candidate as a JSON line (for the examples' output).
pub fn candidate_line(name: &str, space: &SearchSpace, c: &Candidate) -> String {
    let setup: BTreeMap<String, String> = c.setup.picks.iter().map(|(k, idx)| (space.knobs[*k].key.clone(), space.knobs[*k].text(*idx))).collect();
    serde_json::json!({
        "search": name,
        "candidate": c.index,
        "mode": c.mode.as_str(),
        "setup": setup,
        "config_id": c.config_id,
        "value": c.value,
        "best": c.best_so_far,
    })
    .to_string()
}

/// Runs a search: every candidate runs `repeat` god seeds, each its own run folder runs_root/<date>/<time>/ with
/// the search's key in its index.csv row. The search's own folder (named by its start time) gets search.json,
/// search.html and the best input.json. `on_line` gets the live lines of the runs and
/// `on_candidate` each candidate as it is made.
pub fn run_search(
    sr: &SearchRun,
    on_line: &mut dyn FnMut(&str),
    on_candidate: &mut dyn FnMut(&Candidate),
) -> Result<SearchOutcome, SimError> {
    let (dir, key) = crate::report::new_folder(sr.runs_root, &crate::report::now_local())?;
    let file = &sr.loaded.file;
    let base = &sr.loaded.base;
    let space = &sr.loaded.space;
    let base_seed = base.scenario.god_seed.unwrap_or_else(crate::scenario::time_seed);
    let search_name = sr.name.to_string();
    let runner = |cfg: &Scenario, i: usize, mode: Mode| -> Result<f64, SimError> {
        let mut vals = Vec::new();
        for r in 0..file.repeat.max(1) {
            let mut c = cfg.clone();
            c.god_seed = Some(base_seed + r as u64);
            let name = format!("cand{i:03}_s{r}");
            let mut extra = sr.extra.clone();
            extra.push(("search".into(), key.clone()));
            extra.push(("search_name".into(), search_name.clone()));
            extra.push(("candidate".into(), i.to_string()));
            extra.push(("mode".into(), mode.as_str().into()));
            let dest = RunDest { root: sr.runs_root, extra };
            let input = Input { scenario: c, species: base.species.clone() };
            let out = run_input(&input, &format!("{search_name} {name}"), Some(&dest), on_line)?;
            vals.push(if file.use_sim_score { out.score.sim_score } else { out.score.total });
        }
        let (m, sd) = mean_std(&vals);
        Ok(m - 0.5 * sd)
    };
    let candidates = search_loop(file, space, &base.scenario, &sr.loaded.base_idx, runner, |c| on_candidate(c))?;

    let mut best: Option<(usize, f64, Setup)> = None;
    for c in &candidates {
        if let Some(v) = c.value {
            if best.as_ref().map_or(true, |b| v > b.1) {
                best = Some((c.index, v, c.setup.clone()));
            }
        }
    }
    let mut best_input = None;
    if let Some((_, _, setup)) = &best {
        let mut cfg = apply_setup(&base.scenario, space, setup)?;
        cfg.god_seed = Some(base_seed);
        let cfg = cfg.prepare();
        let species = crate::input::species_for(base)?;
        save_input(&dir.join("input.json"), &cfg, &species)?;
        best_input = Some(cfg);
    }
    let doc = search_json(sr.name, file, space, &candidates, &best);
    let json = serde_json::to_string_pretty(&doc).map_err(|e| SimError(e.to_string()))?;
    write_text(&dir.join("search.json"), &json)?;
    write_text(&dir.join("search.html"), &search_html(sr.name, space, &candidates, &best, best_input.as_ref()))?;
    // Now the search's own folder has search.html, the catalog links its runs to it.
    crate::catalog::write_catalog(sr.runs_root)?;
    Ok(SearchOutcome { dir, key, candidates, best })
}

fn write_text(p: &Path, text: &str) -> Result<(), SimError> {
    std::fs::write(p, text).map_err(|e| SimError(format!("{}: {e}", p.display())))
}

fn search_json(name: &str, file: &SearchFile, space: &SearchSpace, cands: &[Candidate], best: &Option<(usize, f64, Setup)>) -> Value {
    let knobs: Vec<Value> = space
        .knobs
        .iter()
        .map(|k| serde_json::json!({ "key": k.key, "values": k.len(), "text": (0..k.len()).map(|i| k.text(i)).collect::<Vec<_>>() }))
        .collect();
    let candidates: Vec<Value> = cands
        .iter()
        .map(|c| {
            let setup: BTreeMap<String, String> =
                c.setup.picks.iter().map(|(k, idx)| (space.knobs[*k].key.clone(), space.knobs[*k].text(*idx))).collect();
            serde_json::json!({
                "candidate": c.index,
                "mode": c.mode.as_str(),
                "value": c.value,
                "best_so_far": c.best_so_far,
                "config_id": c.config_id,
                "setup": setup,
            })
        })
        .collect();
    let best_v = best.as_ref().map(|(i, v, s)| {
        let setup: BTreeMap<String, String> = s.picks.iter().map(|(k, idx)| (space.knobs[*k].key.clone(), space.knobs[*k].text(*idx))).collect();
        serde_json::json!({ "candidate": i, "value": v, "setup": setup })
    });
    serde_json::json!({
        "search": name,
        "file": file,
        "space": knobs,
        "candidates": candidates,
        "best": best_v,
    })
}

/// search.html: the value of each candidate in order (random and nudge marked by colour), the best value so far,
/// and the best setup's knobs. Inline SVG, no script.
fn search_html(name: &str, space: &SearchSpace, cands: &[Candidate], best: &Option<(usize, f64, Setup)>, best_cfg: Option<&Scenario>) -> String {
    let (w, h, pad) = (960.0f64, 300.0f64, 44.0f64);
    let n = cands.len().max(1) as f64;
    let x = |i: f64| pad + (i / (n - 1.0).max(1.0)) * (w - 2.0 * pad);
    let y = |v: f64| h - pad - (v.clamp(0.0, 100.0) / 100.0) * (h - 2.0 * pad);
    let mut svg = format!("<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"search values\">\n");
    svg.push_str(&format!(
        "<line x1=\"{pad}\" y1=\"{0}\" x2=\"{1}\" y2=\"{0}\" stroke=\"#8aa39f\"/><line x1=\"{pad}\" y1=\"{pad}\" x2=\"{pad}\" y2=\"{0}\" stroke=\"#8aa39f\"/>\n",
        h - pad,
        w - pad
    ));
    svg.push_str(&format!(
        "<text x=\"4\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\">100</text><text x=\"{pad}\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\">0</text><text x=\"{}\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\" text-anchor=\"end\">candidate</text>\n",
        pad + 4.0,
        h - pad + 14.0,
        w - pad,
        h - pad + 14.0
    ));
    let mut best_pts = Vec::new();
    let mut run_best: Option<f64> = None;
    for c in cands {
        let Some(v) = c.value else { continue };
        let colour = match c.mode {
            Mode::Base => "#11201f",
            Mode::Random => "#3b6fb6",
            Mode::Nudge => "#d4580b",
            Mode::Skipped => "#9db3b0",
        };
        svg.push_str(&format!(
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"5\" fill=\"{colour}\"><title>candidate {} ({}): {:.1}</title></circle>\n",
            x(c.index as f64),
            y(v),
            c.index,
            c.mode.as_str(),
            v
        ));
        run_best = Some(run_best.map_or(v, |b| b.max(v)));
        best_pts.push(format!("{:.1},{:.1}", x(c.index as f64), y(run_best.unwrap_or(v))));
    }
    if !best_pts.is_empty() {
        svg.push_str(&format!("<polyline fill=\"none\" stroke=\"#2a7f62\" stroke-width=\"2\" points=\"{}\"/>\n", best_pts.join(" ")));
    }
    svg.push_str("</svg>\n");
    let legend = "<p class=\"mute\">Dots: <span style=\"color:#11201f\">base</span>, <span style=\"color:#3b6fb6\">random</span>, <span style=\"color:#d4580b\">nudge</span>. Green line: best so far. Skipped candidates are not run.</p>\n";

    let mut body = format!("<h1>Search: {}</h1>\n<h2>Value per candidate</h2>\n{legend}{svg}", html::esc_text(name));
    let mut rows: Vec<(String, String)> = Vec::new();
    match best {
        Some((i, v, setup)) => {
            rows.push(("candidate".into(), i.to_string()));
            rows.push(("value".into(), format!("{v:.2}")));
            for (k, idx) in &setup.picks {
                rows.push((space.knobs[*k].key.clone(), space.knobs[*k].text(*idx)));
            }
            body.push_str(&html::table_rows("Best setup (knobs changed from the base)", &rows));
        }
        None => body.push_str("<p>No candidate was run.</p>\n"),
    }
    if best_cfg.is_some() {
        body.push_str("<p>The best input is saved as <code>input.json</code> next to this page.</p>\n");
    }
    let mut table = String::from("<h2>Candidates</h2>\n<table>\n<tr><th>#</th><th>mode</th><th>value</th><th>best so far</th></tr>\n");
    for c in cands {
        table.push_str(&format!(
            "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>\n",
            c.index,
            c.mode.as_str(),
            c.value.map(|v| format!("{v:.2}")).unwrap_or_else(|| "-".into()),
            c.best_so_far.map(|v| format!("{v:.2}")).unwrap_or_else(|| "-".into())
        ));
    }
    table.push_str("</table>\n");
    body.push_str(&table);
    html::page(&format!("search {name}"), &body)
}
