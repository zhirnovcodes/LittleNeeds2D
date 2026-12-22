//! Building the app for a scenario, running it (to the duration, to extinction, or until the FPS watchdog stops it),
//! the report and the run folder, and sweep expansion (every combination of --sweep values, each repeated with god
//! seeds seed, seed+1, ...).

use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy_app::{App, FixedUpdate, Last, PreUpdate};
use bevy_ecs::schedule::Schedules;
#[cfg(not(target_arch = "wasm32"))]
use bevy_ecs::schedule::SingleThreadedExecutor;
use bevy_platform::time::Instant;
use bevy_time::TimeUpdateStrategy;
use ln_core::{SimTick, TICK_HZ};

use crate::founders::spawn_founders;
use crate::input::{species_for, Input, Inline};
use crate::metrics::Recorder;
use crate::report::{build_report, write_run, RunDest, RunReport};
use crate::scenario::{apply_overrides, Scenario, SimError};
use crate::score::{score, Score};
use crate::watchdog::Watchdog;
use crate::world_gen::spawn_world;
use crate::SimPlugin;

/// One frame at 60 Hz of real time. The speed then sets how many ticks a frame runs.
pub const FRAME: Duration = Duration::from_micros(16_667);

/// Threads one headless sim uses. The mobile and desktop versions can raise it later.
pub const SIM_THREADS: usize = 1;

/// Builds the app for a prepared scenario: the plugins, the world, the founders (from `inline` species when given,
/// else from the creatures' files). Call `run_scenario` to run it. A native sim uses SIM_THREADS threads: the task
/// pool gets SIM_THREADS - 1 workers (the calling thread does the rest) and every schedule runs one system at a time.
pub fn build_app(s: &Scenario, inline: Option<&Inline>) -> Result<App, SimError> {
    let mut app = App::new();
    app.add_plugins(SimPlugin { scenario: s.clone() });
    spawn_world(app.world_mut(), s)?;
    spawn_founders(app.world_mut(), s, inline)?;
    app.insert_resource(TimeUpdateStrategy::ManualDuration(FRAME));
    one_thread(&mut app);
    Ok(app)
}

/// Sets the pool and the executors after every plugin and system is in the app (so every schedule has its executor).
#[cfg(not(target_arch = "wasm32"))]
fn one_thread(app: &mut App) {
    bevy_tasks::ComputeTaskPool::get_or_init(|| {
        bevy_tasks::TaskPoolBuilder::new().num_threads(SIM_THREADS - 1).build()
    });
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
}

/// The browser has one thread already.
#[cfg(target_arch = "wasm32")]
fn one_thread(_app: &mut App) {}

/// What a run produced: its report and score, the input as used, the run folder (when written), and the lines
/// (live metrics) and log (deaths, births, new species, extinctions) it printed.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub input: Scenario,
    pub report: RunReport,
    pub score: Score,
    pub folder: Option<PathBuf>,
    pub metrics: Vec<String>,
    pub log: Vec<String>,
}

/// Runs a RON-style scenario (species from its creatures' files). `label` names the run folder. Every live line goes
/// to `on_line` as it is made. When `runs_dir` is given, the run folder is written there.
pub fn run_scenario(
    input: &Scenario,
    label: &str,
    runs_dir: Option<&Path>,
    on_line: &mut dyn FnMut(&str),
) -> Result<Outcome, SimError> {
    let dest = runs_dir.map(|root| RunDest { root, extra: Vec::new() });
    run_input(&Input { scenario: input.clone(), species: None }, label, dest.as_ref(), on_line)
}

/// Runs an input (a scenario with its species: inlined or from files). The run folder is written where `dest` says.
pub fn run_input(
    input: &Input,
    label: &str,
    dest: Option<&RunDest>,
    on_line: &mut dyn FnMut(&str),
) -> Result<Outcome, SimError> {
    let started = Instant::now();
    run_input_clocked(input, label, dest, on_line, &mut || started.elapsed().as_secs_f64())
}

/// As run_input, with the wall clock given: `wall_s` returns the seconds of wall time since the run started. It is
/// read once after every frame (for the map-time watchdog) and once at the end. Tests pass a fake clock to make a run slow.
pub fn run_input_clocked(
    input: &Input,
    label: &str,
    dest: Option<&RunDest>,
    on_line: &mut dyn FnMut(&str),
    wall_s: &mut dyn FnMut() -> f64,
) -> Result<Outcome, SimError> {
    let start = crate::report::now_local();
    let s = input.scenario.prepare();
    s.validate()?;
    let mut app = build_app(&s, input.species.as_ref())?;
    let target = (s.run.seconds * TICK_HZ).round() as u64;

    let config_line = format!("{{\"config\":{}}}", serde_json::to_string(&s).map_err(|e| SimError(e.to_string()))?);
    on_line(&config_line);

    let mut dog = Watchdog::for_cfg(&s.run.watchdog);
    let mut metrics: Vec<String> = Vec::new();
    let mut log: Vec<String> = Vec::new();
    let mut ended_by_extinction = false;
    let mut stop = None;
    loop {
        let tick = app.world().resource::<SimTick>().0;
        if tick >= target {
            break;
        }
        app.update();
        let (lines, notes, alive, started_rec) = {
            let mut rec = app.world_mut().resource_mut::<Recorder>();
            (std::mem::take(&mut rec.lines), std::mem::take(&mut rec.log), rec.alive, rec.started)
        };
        for l in &lines {
            on_line(l);
        }
        metrics.extend(lines);
        log.extend(notes);
        if let Some(d) = dog.as_mut() {
            let (ms, ticks) = {
                let m = app.world().resource::<crate::map_load::MapMeter>();
                (m.total_ms, m.total_ticks)
            };
            if let Some(st) = d.feed(wall_s(), ms, ticks) {
                stop = Some(st);
                break;
            }
        }
        if s.run.stop_on_extinction && started_rec && alive == 0 {
            ended_by_extinction = true;
            break;
        }
    }
    let wall = wall_s();
    finish_samples(app.world_mut());
    let (lines, notes) = {
        let mut rec = app.world_mut().resource_mut::<Recorder>();
        (std::mem::take(&mut rec.lines), std::mem::take(&mut rec.log))
    };
    for l in &lines {
        on_line(l);
    }
    metrics.extend(lines);
    log.extend(notes);

    let report = build_report(app.world_mut(), &s, wall, ended_by_extinction, stop);
    let sc = score(&report, &s.score_weights);
    let folder = match dest {
        Some(d) => {
            let species = species_for(input)?;
            Some(write_run(d, label, &start, &s, &species, &report, &sc, &metrics)?)
        }
        None => None,
    };
    Ok(Outcome { input: s, report, score: sc, folder, metrics, log })
}

/// The last tick is always in the samples, so the curves end where the run ended.
fn finish_samples(world: &mut bevy_ecs::world::World) {
    let tick = world.resource::<SimTick>().0;
    let rec = world.resource::<Recorder>();
    let last_sampled = rec.samples.last().map(|(t, _)| *t);
    if rec.started && last_sampled != Some(tick) {
        let counts = rec.alive_per_species.clone();
        world.resource_mut::<Recorder>().samples.push((tick, counts));
    }
}

/// Every combination of the sweep values (in the order given), each repeated `repeat` times with god seeds
/// seed, seed+1, ... The base is prepared first, so every configuration starts from the same seed.
pub fn expand_sweep(base: &Scenario, sweeps: &[(String, Vec<String>)], repeat: u32) -> Result<Vec<Scenario>, SimError> {
    let base = base.prepare();
    let mut combos: Vec<Vec<(String, String)>> = vec![Vec::new()];
    for (key, values) in sweeps {
        if values.is_empty() {
            return Err(SimError(format!("--sweep {key}: no values")));
        }
        let mut next = Vec::new();
        for c in &combos {
            for v in values {
                let mut c2 = c.clone();
                c2.push((key.clone(), v.clone()));
                next.push(c2);
            }
        }
        combos = next;
    }
    let mut out = Vec::new();
    for combo in combos {
        let cfg = apply_overrides(&base, &combo)?;
        for r in 0..repeat.max(1) {
            let mut x = cfg.clone();
            x.god_seed = Some(base.seed() + r as u64);
            out.push(x);
        }
    }
    Ok(out)
}

/// The order the built schedules run, as system names (for --print-order). Initialises the schedules first; it does
/// not tick the world.
pub fn system_order(app: &mut App) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    out.insert("PreUpdate".into(), serde_json::json!(order_of(app, PreUpdate)));
    out.insert("FixedUpdate".into(), serde_json::json!(order_of(app, FixedUpdate)));
    out.insert("Last".into(), serde_json::json!(order_of(app, Last)));
    serde_json::Value::Object(out)
}

fn order_of<L: bevy_ecs::schedule::ScheduleLabel + Clone>(app: &mut App, label: L) -> Vec<String> {
    app.world_mut().schedule_scope(label.clone(), |world, schedule| {
        let _ = schedule.initialize(world);
    });
    let schedules = app.world().resource::<Schedules>();
    match schedules.get(label).and_then(|s| s.systems().ok()) {
        Some(iter) => iter.map(|(_, sys)| sys.name().to_string()).collect(),
        None => Vec::new(),
    }
}
