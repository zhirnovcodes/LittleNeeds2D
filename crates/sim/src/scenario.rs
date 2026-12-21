//! The scenario file: its input groups, their defaults and checks, the --set overrides, the path rules, and the
//! machine and seed defaults. Every group but `creatures` may be left out. Unknown keys fail with their path.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::score::ScoreWeights;
use crate::tuning::{Params, UpdateTimes};
use crate::watchdog::WatchdogCfg;

/// Any error the sim reports. The message names the field (a dotted path) or the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimError(pub String);

/// Reads a text file, without the UTF-8 byte order mark some editors (Notepad, PowerShell 5) put in front.
pub fn read_text(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(match text.strip_prefix('\u{feff}') { Some(t) => t.to_string(), None => text })
}

impl std::fmt::Display for SimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SimError {}

pub fn err<T>(msg: impl Into<String>) -> Result<T, SimError> {
    Err(SimError(msg.into()))
}

/// Where the run ran. Empty fields are filled in by `prepare` (see `machine_defaults`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Machine {
    pub platform: String,
    pub computer: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Run {
    /// Sim seconds.
    pub seconds: f64,
    /// Relative speed, 0.5 to 4.
    pub speed: f64,
    pub stop_on_extinction: bool,
    /// The most points a report curve keeps (at least 4).
    pub curve_nodes: u32,
    /// Ticks between two curve samples.
    pub sample_every_ticks: u32,
    /// The FPS watchdog (spec 12.4). Left out: on, with its defaults. None: the run is never stopped for being slow.
    #[serde(default = "watchdog_on", deserialize_with = "plain_option")]
    pub watchdog: Option<WatchdogCfg>,
}

/// A run group without a `watchdog` key has the watchdog on, like a file without a run group.
fn watchdog_on() -> Option<WatchdogCfg> {
    Some(WatchdogCfg::default())
}

impl Default for Run {
    fn default() -> Self {
        Self {
            seconds: 3600.0,
            speed: 4.0,
            stop_on_extinction: true,
            curve_nodes: 64,
            sample_every_ticks: 30,
            watchdog: watchdog_on(),
        }
    }
}

/// Random objects scattered over the world: `spread` is the covered share (0..1), `size` the (min, max) side in texels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scatter {
    pub spread: f32,
    pub size: (f32, f32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct World {
    /// Texels (0.1 m each); multiples of 16.
    pub w: u32,
    pub h: u32,
    pub rocks: Scatter,
    pub algae: Scatter,
    pub weed: Scatter,
    /// Where grass can grow.
    pub soil: SoilCfg,
    /// Where the first creatures start. None: anywhere in the world.
    #[serde(default, deserialize_with = "plain_option")]
    pub spawn: Option<SpawnCfg>,
}

/// The first creatures start together in a few square chunks, so they meet in a large world. One chunk is in the middle
/// of the world, the god seed picks the others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpawnCfg {
    /// Side of a chunk in cells.
    pub chunk: u32,
    /// How many chunks. A small world uses as many as fit.
    pub chunks: u32,
}

impl Default for SpawnCfg {
    fn default() -> Self {
        Self { chunk: 128, chunks: 4 }
    }
}

/// Bare ground: areas where no grass grows, the same for every kind of grass. Perlin noise draws them (see soil.rs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoilCfg {
    /// Share of the world that is bare, 0 to 0.9.
    pub bare: f32,
    /// Cells per noise period: a bare area is about this wide.
    pub scale: f32,
}

impl Default for SoilCfg {
    fn default() -> Self {
        Self { bare: 0.35, scale: 64.0 }
    }
}

impl Default for World {
    fn default() -> Self {
        Self {
            w: 256,
            h: 160,
            rocks: Scatter { spread: 0.04, size: (6.0, 20.0) },
            algae: Scatter { spread: 0.15, size: (2.0, 6.0) },
            weed: Scatter { spread: 0.10, size: (4.0, 12.0) },
            soil: SoilCfg::default(),
            spawn: None,
        }
    }
}

/// Level of detail (see the lod crate): the maps are at full detail near the viewport and coarser farther out.
/// Off by default, so a file without `lod` runs at full detail everywhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LodCfg {
    pub enabled: bool,
    /// Px per cell at the game's furthest zoom.
    pub zoom_min: f32,
    /// Px per cell at the game's closest zoom.
    pub zoom_max: f32,
    /// The game's fixed screen, in px (each side 64 to 8192).
    pub screen_px: (u32, u32),
    /// Real seconds a new detail shift must stay wanted before it is used (the game: 0.3, so a zoom rebuilds the maps
    /// once when it stops). 0: at once.
    pub shift_settle_s: f32,
}

impl Default for LodCfg {
    fn default() -> Self {
        Self { enabled: false, zoom_min: 4.0, zoom_max: 8.0, screen_px: (1920, 1080), shift_settle_s: 0.0 }
    }
}

/// Where the viewport is, for the whole run (it never moves). `centre` is in cells (0..=w, 0..=h); None is the middle
/// of the world. `zoom` is px per cell, from lod.zoom_min to lod.zoom_max.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewCfg {
    #[serde(default, deserialize_with = "plain_option")]
    pub centre: Option<(f32, f32)>,
    pub zoom: f32,
}

impl Default for ViewCfg {
    fn default() -> Self {
        Self { centre: None, zoom: 8.0 }
    }
}

/// Cells per metre: a cell is 0.1 m.
const CELLS_PER_M: f32 = 10.0;

/// One founder group: a mother and a father species file (paths as written, or absolute after loading).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Creature {
    pub name: String,
    pub mother: String,
    pub father: String,
    pub count: u32,
    /// Share of males among the founders. None: the species' own male_ratio.
    #[serde(default)]
    pub sex_ratio: Option<f32>,
}

/// The whole input of a run. `creatures` is required; the other groups take their defaults when left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// None: a time-based seed is picked and written into the report.
    #[serde(default)]
    pub god_seed: Option<u64>,
    #[serde(default)]
    pub machine: Machine,
    #[serde(default)]
    pub run: Run,
    #[serde(default)]
    pub world: World,
    #[serde(default)]
    pub lod: LodCfg,
    #[serde(default)]
    pub viewport: ViewCfg,
    pub creatures: Vec<Creature>,
    #[serde(default)]
    pub update_times: UpdateTimes,
    #[serde(default)]
    pub bacteria: crate::bacteria::BacteriaCfg,
    #[serde(default)]
    pub params: Params,
    #[serde(default)]
    pub score_weights: ScoreWeights,
}

/// Parses a scenario from RON text. Errors name the field that failed. Paths are not resolved here.
pub fn parse_scenario(text: &str) -> Result<Scenario, SimError> {
    let s: Scenario = parse_ron(text, "scenario")?;
    s.validate()?;
    Ok(s)
}

/// An optional field written plain (`x`) or as `Some(x)`, `None` or `null`. RON 0.8 needs `Some(..)` for an Option,
/// and the spec's hand-written files drop it; input.json writes null. Use with `#[serde(default, deserialize_with)]`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Maybe<T> {
    Opt(Option<T>),
    Plain(T),
}

pub fn plain_option<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    match Maybe::<T>::deserialize(d)? {
        Maybe::Opt(o) => Ok(o),
        Maybe::Plain(v) => Ok(Some(v)),
    }
}

/// Parses any RON document into T. Errors name the field that failed; `what` names the document in the message.
pub fn parse_ron<T: serde::de::DeserializeOwned>(text: &str, what: &str) -> Result<T, SimError> {
    let mut de = ron::Deserializer::from_str(text).map_err(|e| SimError(format!("{what}: {e}")))?;
    serde_path_to_error::deserialize(&mut de).map_err(path_error)
}

/// Reads a scenario file. Relative species paths are resolved against the file's own folder.
pub fn load_scenario(path: &Path) -> Result<Scenario, SimError> {
    let text = crate::scenario::read_text(path).map_err(|e| SimError(format!("{}: {e}", path.display())))?;
    let mut s = parse_scenario(&text).map_err(|e| SimError(format!("{}: {}", path.display(), e.0)))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    for c in &mut s.creatures {
        c.mother = resolve(dir, &c.mother);
        c.father = resolve(dir, &c.father);
    }
    Ok(s)
}

fn resolve(dir: &Path, p: &str) -> String {
    let joined = if Path::new(p).is_absolute() { Path::new(p).to_path_buf() } else { dir.join(p) };
    match std::fs::canonicalize(&joined) {
        Ok(c) => {
            let s = c.display().to_string();
            s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
        }
        Err(_) => joined.display().to_string(),
    }
}

fn path_error(e: serde_path_to_error::Error<ron::Error>) -> SimError {
    let path = e.path().to_string();
    let inner = e.inner().to_string();
    if path == "." { SimError(inner) } else { SimError(format!("{path}: {inner}")) }
}

impl Scenario {
    /// Range and consistency checks. The message names the field.
    pub fn validate(&self) -> Result<(), SimError> {
        let r = &self.run;
        if !(r.seconds.is_finite() && r.seconds > 0.0 && r.seconds <= 1.0e6) {
            return err(format!("run.seconds: must be above 0 (got {})", r.seconds));
        }
        if !(0.5..=4.0).contains(&r.speed) {
            return err(format!("run.speed: must be between 0.5 and 4 (got {})", r.speed));
        }
        if r.curve_nodes < 4 {
            return err(format!("run.curve_nodes: must be at least 4 (got {})", r.curve_nodes));
        }
        if r.sample_every_ticks < 1 {
            return err("run.sample_every_ticks: must be at least 1");
        }
        if let Some(w) = &r.watchdog {
            if !(w.min_fps.is_finite() && w.min_fps > 0.0) {
                return err(format!("run.watchdog.min_fps: must be above 0 (got {})", w.min_fps));
            }
            if !(w.for_s.is_finite() && w.for_s > 0.0) {
                return err(format!("run.watchdog.for_s: must be above 0 (got {})", w.for_s));
            }
            if !(w.grace_s.is_finite() && w.grace_s >= 0.0) {
                return err(format!("run.watchdog.grace_s: must be 0 or more (got {})", w.grace_s));
            }
        }
        let w = &self.world;
        for (name, v) in [("world.w", w.w), ("world.h", w.h)] {
            if v == 0 || v % 16 != 0 || v > 4096 {
                return err(format!("{name}: must be a multiple of 16, at most 4096 (got {v})"));
            }
        }
        for (name, sc) in [("world.rocks", &w.rocks), ("world.algae", &w.algae), ("world.weed", &w.weed)] {
            if !(0.0..=1.0).contains(&sc.spread) {
                return err(format!("{name}.spread: must be between 0 and 1 (got {})", sc.spread));
            }
            let (lo, hi) = sc.size;
            if !(lo > 0.0 && lo <= hi && hi.is_finite()) {
                return err(format!("{name}.size: needs 0 < min <= max (got ({lo}, {hi}))"));
            }
        }
        if !(0.0..=0.9).contains(&w.soil.bare) {
            return err(format!("world.soil.bare: must be between 0 and 0.9 (got {})", w.soil.bare));
        }
        if !(w.soil.scale.is_finite() && w.soil.scale >= 4.0) {
            return err(format!("world.soil.scale: must be 4 or more (got {})", w.soil.scale));
        }
        if let Some(sp) = &w.spawn {
            if !(16..=4096).contains(&sp.chunk) {
                return err(format!("world.spawn.chunk: must be from 16 to 4096 cells (got {})", sp.chunk));
            }
            if sp.chunks < 1 {
                return err("world.spawn.chunks: must be at least 1");
            }
        }
        let l = &self.lod;
        if !(l.zoom_min.is_finite() && l.zoom_min > 0.0) {
            return err(format!("lod.zoom_min: must be above 0 (got {})", l.zoom_min));
        }
        if !(l.zoom_max.is_finite() && l.zoom_max >= l.zoom_min) {
            return err(format!("lod.zoom_max: must be at least lod.zoom_min {} (got {})", l.zoom_min, l.zoom_max));
        }
        let (sx, sy) = l.screen_px;
        if !(64..=8192).contains(&sx) || !(64..=8192).contains(&sy) {
            return err(format!("lod.screen_px: each side must be from 64 to 8192 px (got ({sx}, {sy}))"));
        }
        let v = &self.viewport;
        if !(v.zoom.is_finite() && v.zoom >= l.zoom_min && v.zoom <= l.zoom_max) {
            return err(format!(
                "viewport.zoom: must be between lod.zoom_min {} and lod.zoom_max {} (got {})",
                l.zoom_min, l.zoom_max, v.zoom
            ));
        }
        if let Some((x, y)) = v.centre {
            let inside = x.is_finite()
                && y.is_finite()
                && (0.0..=w.w as f32).contains(&x)
                && (0.0..=w.h as f32).contains(&y);
            if !inside {
                return err(format!(
                    "viewport.centre: must be inside the world, 0..={} and 0..={} cells (got ({x}, {y}))",
                    w.w, w.h
                ));
            }
        }
        if self.creatures.is_empty() {
            return err("creatures: at least one creature group is needed");
        }
        for (i, c) in self.creatures.iter().enumerate() {
            if c.name.trim().is_empty() {
                return err(format!("creatures[{i}].name: must not be empty"));
            }
            if self.creatures[..i].iter().any(|o| o.name == c.name) {
                return err(format!("creatures[{i}].name: \"{}\" is used twice", c.name));
            }
            if let Some(r) = c.sex_ratio {
                if !(0.0..=1.0).contains(&r) {
                    return err(format!("creatures.{}.sex_ratio: must be between 0 and 1 (got {r})", c.name));
                }
            }
        }
        for (name, v) in self.update_times.entries() {
            if v == 0 {
                return err(format!("update_times.{name}: must be at least 1 tick"));
            }
        }
        self.bacteria.validate().map_err(SimError)?;
        let sc = self.params.actions.spray_chance;
        if !(0.0..=1.0).contains(&sc) {
            return err(format!("params.actions.spray_chance: must be between 0 and 1 (got {sc})"));
        }
        self.params.objects.algae.validate("params.objects.algae")?;
        self.params.objects.weed.validate("params.objects.weed")?;
        let sw = self.score_weights.values();
        if sw.iter().any(|v| !v.is_finite() || *v < 0.0) || sw.iter().sum::<f64>() <= 0.0 {
            return err("score_weights: every weight must be 0 or more, with a positive sum");
        }
        Ok(())
    }

    /// Fills the empty machine fields and the god seed, so the input written to a report is complete.
    pub fn prepare(&self) -> Scenario {
        let mut s = self.clone();
        let (platform, computer) = machine_defaults(&s.machine);
        s.machine = Machine { platform, computer };
        if s.god_seed.is_none() {
            s.god_seed = Some(time_seed());
        }
        s
    }

    pub fn seed(&self) -> u64 {
        self.god_seed.unwrap_or(0)
    }

    /// The LOD settings the maps get: the lod group, with the chunk size and shift at their defaults.
    pub fn lod_settings(&self) -> lod::LodSettings {
        let d = lod::LodSettings::default();
        let (sx, sy) = self.lod.screen_px;
        lod::LodSettings {
            enabled: self.lod.enabled,
            zoom_min: self.lod.zoom_min,
            zoom_max: self.lod.zoom_max,
            screen_px: bevy_math::UVec2::new(sx, sy),
            chunk: d.chunk,
            min_shift: d.min_shift,
            shift_settle_s: self.lod.shift_settle_s.max(0.0),
        }
    }

    /// The viewport in metres (cells / 10). The centre defaults to the middle of the world; the size is the screen
    /// at the zoom.
    pub fn viewport(&self) -> lod::Viewport {
        let (cx, cy) = self.viewport.centre.unwrap_or((self.world.w as f32 / 2.0, self.world.h as f32 / 2.0));
        let (sx, sy) = self.lod.screen_px;
        let zoom = self.viewport.zoom;
        lod::Viewport {
            centre: bevy_math::Vec2::new(cx, cy) / CELLS_PER_M,
            size_m: bevy_math::Vec2::new(sx as f32, sy as f32) / zoom / CELLS_PER_M,
            zoom,
        }
    }
}

/// The platform and computer names a run records when the input leaves them empty.
pub fn machine_defaults(m: &Machine) -> (String, String) {
    let platform = if m.platform.trim().is_empty() {
        #[cfg(target_arch = "wasm32")]
        {
            "wasm-browser".to_string()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            format!("{}-{}-native", std::env::consts::OS, std::env::consts::ARCH)
        }
    } else {
        m.platform.trim().to_string()
    };
    let computer = if m.computer.trim().is_empty() {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "unknown".to_string())
    } else {
        m.computer.trim().to_string()
    };
    (platform, computer)
}

/// A seed from the clock (native) or the monotonic clock (browser).
pub fn time_seed() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let t = bevy_platform::time::Instant::now();
        let _ = t;
        0x5EED
    }
}

/// Applies `key=value` overrides (dotted paths; creatures are addressed by name) and checks the result.
/// Values are read as JSON when they parse (numbers, booleans, arrays), otherwise as text.
pub fn apply_overrides(base: &Scenario, sets: &[(String, String)]) -> Result<Scenario, SimError> {
    let mut v = serde_json::to_value(base).map_err(|e| SimError(e.to_string()))?;
    apply_json_sets(&mut v, sets)?;
    let s: Scenario = serde_path_to_error::deserialize(v).map_err(|e: serde_path_to_error::Error<serde_json::Error>| {
        let path = e.path().to_string();
        if path == "." { SimError(e.inner().to_string()) } else { SimError(format!("{path}: {}", e.inner())) }
    })?;
    s.validate()?;
    Ok(s)
}

/// Sets dotted keys in any JSON document (the scenario's, or a search file's). Same rules as apply_overrides: a key
/// that does not exist is an error that names it.
pub fn apply_json_sets(v: &mut Value, sets: &[(String, String)]) -> Result<(), SimError> {
    for (key, raw) in sets {
        let value: Value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone()));
        set_path(v, key, value)?;
    }
    Ok(())
}

/// Parses a `key=value` pair from the command line.
pub fn parse_set(arg: &str) -> Result<(String, String), SimError> {
    match arg.split_once('=') {
        Some((k, v)) if !k.trim().is_empty() => Ok((k.trim().to_string(), v.trim().to_string())),
        _ => err(format!("--set {arg}: expected group.key=value")),
    }
}

fn set_path(root: &mut Value, key: &str, value: Value) -> Result<(), SimError> {
    let segs: Vec<&str> = key.split('.').collect();
    let mut cur = root;
    for (i, seg) in segs.iter().enumerate() {
        let last = i + 1 == segs.len();
        let unknown = || SimError(format!("unknown key `{key}` (no `{seg}` here)"));
        match cur {
            Value::Object(map) => {
                if !map.contains_key(*seg) {
                    return Err(unknown());
                }
                if last {
                    map.insert(seg.to_string(), value);
                    return Ok(());
                }
                cur = map.get_mut(*seg).ok_or_else(unknown)?;
            }
            Value::Array(items) => {
                let idx = match seg.parse::<usize>() {
                    Ok(n) => n,
                    Err(_) => items
                        .iter()
                        .position(|e| e.get("name").and_then(Value::as_str) == Some(*seg))
                        .ok_or_else(unknown)?,
                };
                if idx >= items.len() {
                    return Err(unknown());
                }
                if last {
                    return err(format!("unknown key `{key}`: a list entry cannot be replaced"));
                }
                cur = &mut items[idx];
            }
            _ => return Err(unknown()),
        }
    }
    err(format!("unknown key `{key}`"))
}

/// Flattens a JSON value to dotted keys. Lists of named objects use the name (creatures.minnow.count); lists of
/// numbers become "a;b"; other lists are left out.
pub fn flatten(v: &Value, prefix: &str, out: &mut BTreeMap<String, String>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten(child, &key, out);
            }
        }
        Value::Array(items) => {
            if items.iter().all(|e| e.is_number()) && !items.is_empty() {
                let s: Vec<String> = items.iter().map(|e| e.to_string()).collect();
                out.insert(prefix.to_string(), s.join(";"));
            } else {
                for item in items {
                    if let Some(name) = item.get("name").and_then(Value::as_str) {
                        flatten(item, &format!("{prefix}.{name}"), out);
                    }
                }
            }
        }
        Value::Null => {
            out.insert(prefix.to_string(), String::new());
        }
        Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        other => {
            out.insert(prefix.to_string(), other.to_string());
        }
    }
}
