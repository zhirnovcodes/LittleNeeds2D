//! Live metrics and the raw samples the report is built from. Recorder collects every tick (populations, deaths,
//! births, actions, food, per-crate time, NaN and leak checks); FrameLog collects every frame (wall time, ticks, memory).
//! The live JSON line is written once per sim second and drained by the runner, which prints it and keeps it.

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy_ecs::entity::Entity;
use serde::{Deserialize, Serialize};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Local, Query, Res, ResMut, Resource, With, Without};
use bevy_ecs::resource::IsResource;
use bevy_ecs::world::World;
use bevy_platform::time::Instant;
use ln_core::{ActionId, SimStats, SimTick, Transform2, TICK_HZ};
use actions::{ActionChain, ActionsMetrics};
use dna::build::Species;
use dna::chain::Dna;
use dna::species::{SpeciesBorn, SpeciesRegistry};
use dna::DnaMetrics;
use maps::Edible;
use needs::NeedsMetrics;
use need_based_ai::NeedAiMetrics;
use pathfinding::PathMetrics;
use physics::PhysicsMetrics;
use stats::{Stats, StatsMetrics};
use vision::VisionMetrics;

use crate::grass::{grass_counts, Grass};
use crate::lifecycle::{Corpse, Poop, Rock, SimSettings};

/// The eight per-crate time groups, in the order of Recorder::ms_sum.
pub const MS_GROUPS: [&str; 8] = ["physics", "vision", "needs", "need_ai", "pathfinding", "actions", "dna", "stats"];

/// The nine actions, by ActionId (0..8).
pub const ACTION_NAMES: [&str; 9] = ["Wander", "Idle", "Eat", "Attack", "Flee", "Rest", "Socialize", "Toilet", "Sleep"];
/// The sub-action kinds, in actions' SUB_KINDS order.
pub const SUB_NAMES: [&str; 7] = ["MoveTo", "PathTo", "Bite", "Sleep", "Intercourse", "DropPoop", "Idle"];
/// The four fail codes, in FailCode::index order.
pub const FAIL_NAMES: [&str; 4] = ["Gone", "NoPath", "Timeout", "Unreachable"];

/// Mean and max of a list of lifespans (sim seconds).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LifeStat {
    pub n: u64,
    pub sum_s: f64,
    pub max_s: f64,
}

impl LifeStat {
    pub fn add(&mut self, s: f64) {
        self.n += 1;
        self.sum_s += s;
        self.max_s = self.max_s.max(s);
    }

    pub fn mean(&self) -> f64 {
        if self.n == 0 { 0.0 } else { self.sum_s / self.n as f64 }
    }
}

/// Food in and out: the ledger is initial + spawned + regrown − decayed − left at the end = eaten (by bites).
#[derive(Clone, Debug, Default)]
pub struct FoodLedger {
    pub initial: f64,
    pub spawned: f64,
    pub regrown: f64,
    pub decayed: f64,
    pub bites_per_species: BTreeMap<String, u64>,
}

/// Action counts over the whole run.
#[derive(Clone, Debug, Default)]
pub struct ActionTotals {
    pub starts: [u64; 9],
    pub success: u64,
    pub fail: [u64; 4],
    pub canceled: u64,
    pub forced: u64,
    pub skipped: [u64; 7],
    pub cancel_timeouts: u64,
    pub bites: u64,
    pub kills: u64,
}

/// Everything the report needs, collected tick by tick. Nothing in the simulation reads it.
#[derive(Resource, Default)]
pub struct Recorder {
    pub started: bool,
    /// (tick, count per species id), every sample_every_ticks.
    pub samples: Vec<(u64, Vec<u32>)>,
    /// (tick, grass count per kind), at the same ticks as samples.
    pub grass_samples: Vec<(u64, [u32; 2])>,
    pub sample_every: u64,
    pub start_counts: Vec<u32>,
    pub alive: u32,
    pub alive_per_species: Vec<u32>,
    pub extinct_at: Vec<Option<u64>>,
    /// Per species: had at least one creature alive at some tick (a born species is only extinct after this).
    pub ever_alive: Vec<bool>,
    pub last_death: Option<u64>,
    pub deaths_total: u64,
    pub deaths_cause: BTreeMap<String, u64>,
    pub deaths_species: BTreeMap<String, u64>,
    pub life_all: LifeStat,
    pub life_born: LifeStat,
    pub life_founder: LifeStat,
    pub life_species: BTreeMap<String, LifeStat>,
    pub births: u64,
    pub births_species: BTreeMap<String, u64>,
    pub max_generation: u32,
    pub mothers: HashSet<Entity>,
    /// Females among the creatures alive at the first recorded tick (the founders).
    pub females_at_start: u32,
    pub pregnancies: u64,
    pub new_species: Vec<(String, [String; 2])>,
    pub poop_dropped: u64,
    /// Deaths the DNA check caused (the creature's DnaRef named no DNA), cumulative.
    pub no_dna: u64,
    pub food: FoodLedger,
    pub actions: ActionTotals,
    pub ms_sum: [f64; 8],
    pub ms_max: [f64; 8],
    pub ms_ticks: u64,
    pub nan_count: u64,
    pub leaked: u64,
    pub max_entities: u64,
    pub max_pop: u32,
    pub max_pop_tick: u64,
    /// Lines for the live output and the testbed log, drained by the runner.
    pub lines: Vec<String>,
    pub log: Vec<String>,
    pub sec_ms_sum: [f64; 8],
    pub sec_ticks: u64,
    pub last_tick: u64,
    pub max_mem_mb: f64,
    pub final_mem_mb: f64,
}

impl Recorder {
    pub fn record_death(&mut self, name: &str, cause: &str, lifespan_s: f64, founder: bool, tick: u64) {
        self.deaths_total += 1;
        *self.deaths_cause.entry(cause.to_string()).or_default() += 1;
        *self.deaths_species.entry(name.to_string()).or_default() += 1;
        self.life_all.add(lifespan_s);
        if founder {
            self.life_founder.add(lifespan_s);
        } else {
            self.life_born.add(lifespan_s);
        }
        self.life_species.entry(name.to_string()).or_default().add(lifespan_s);
        self.last_death = Some(tick);
        self.log.push(format!("t={:.1} death {name} ({cause}, {lifespan_s:.1} s)", tick as f64 / TICK_HZ));
    }

    pub fn record_birth(&mut self, name: &str, generation: u32, tick: u64) {
        self.births += 1;
        *self.births_species.entry(name.to_string()).or_default() += 1;
        self.max_generation = self.max_generation.max(generation);
        self.log.push(format!("t={:.1} birth {name} (generation {generation})", tick as f64 / TICK_HZ));
    }
}

/// One frame of the run: when it ended (wall s since the first frame), how long it took, and its ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameRec {
    pub end_s: f64,
    pub ms: f64,
    pub ticks: u32,
}

#[derive(Resource, Default)]
pub struct FrameLog {
    pub t0: Option<Instant>,
    pub frame_start: Option<Instant>,
    pub frames: Vec<FrameRec>,
    pub last_mem_sec: u64,
    pub mem_max_mb: f64,
    pub mem_final_mb: f64,
}

/// Memory of this process in MB (native), or 0 where the platform has no figure.
pub fn process_mb() -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        memory_stats::memory_stats().map(|m| m.physical_mem as f64 / (1024.0 * 1024.0)).unwrap_or(0.0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        0.0
    }
}

/// First in FixedFirst-free frame order: PreUpdate-time stamp of the frame's start.
pub fn frame_start(mut log: ResMut<FrameLog>) {
    let now = Instant::now();
    if log.t0.is_none() {
        log.t0 = Some(now);
    }
    log.frame_start = Some(now);
}

/// Last (after core's measure_speed): the frame's wall time and ticks, and memory once per sim second.
pub fn frame_end(stats: Res<SimStats>, tick: Res<SimTick>, mut log: ResMut<FrameLog>) {
    let now = Instant::now();
    let (Some(t0), Some(start)) = (log.t0, log.frame_start) else { return };
    let end_s = now.duration_since(t0).as_secs_f64();
    let ms = now.duration_since(start).as_secs_f64() * 1000.0;
    log.frames.push(FrameRec { end_s, ms, ticks: stats.ticks_last_frame });
    let sec = tick.0 / TICK_HZ as u64;
    if sec != log.last_mem_sec {
        log.last_mem_sec = sec;
        let mb = process_mb();
        log.mem_max_mb = log.mem_max_mb.max(mb);
        log.mem_final_mb = mb;
    }
}

/// Counts the actions started (a change of the current ActionId) and adds this tick's action metrics.
pub fn action_tally(
    mut last: Local<HashMap<Entity, Option<ActionId>>>,
    chains: Query<(Entity, &ActionChain)>,
    m: Res<ActionsMetrics>,
    mut rec: ResMut<Recorder>,
) {
    let mut next = HashMap::with_capacity(last.len());
    for (e, chain) in &chains {
        let cur = chain.current_action();
        if cur.is_some() && last.get(&e).copied().flatten() != cur {
            if let Some(a) = cur {
                if (a.0 as usize) < 9 {
                    rec.actions.starts[a.0 as usize] += 1;
                }
            }
        }
        next.insert(e, cur);
    }
    *last = next;
    let a = &mut rec.actions;
    a.success += m.success as u64;
    for k in 0..4 {
        a.fail[k] += m.fail[k] as u64;
    }
    a.canceled += m.canceled as u64;
    a.forced += m.forced as u64;
    a.cancel_timeouts += m.cancel_timeouts as u64;
    for k in 0..7 {
        a.skipped[k] += m.skipped[k] as u64;
    }
    a.bites += m.bites as u64;
    a.kills += m.kills as u64;
}

/// Records the new species the mixing made (one message per new species).
pub fn species_born_system(mut msgs: MessageReader<SpeciesBorn>, registry: Res<SpeciesRegistry>, mut rec: ResMut<Recorder>) {
    for m in msgs.read() {
        let name = registry.get(m.species).map(|i| i.name.clone()).unwrap_or_else(|| "?".into());
        let parent = |id| registry.get(id).map(|i| i.name.clone()).unwrap_or_else(|| "?".into());
        let parents = [parent(m.parents.0), parent(m.parents.1)];
        rec.log.push(format!("new species {name} from {} x {}", parents[0], parents[1]));
        rec.new_species.push((name, parents));
    }
}

/// Once per tick (Record set, after the tally): per-species counts and samples, first-death and extinction times,
/// per-crate time, NaN and entity checks, and the live line on each sim second.
pub fn record_tick(world: &mut World) {
    let tick = world.resource::<SimTick>().0;
    let n_species = world.resource::<SpeciesRegistry>().len();
    let sample_every = world.resource::<Recorder>().sample_every.max(1);
    let registry_names: Vec<String> = world
        .resource::<SpeciesRegistry>()
        .iter()
        .map(|i| i.name.clone())
        .collect();

    if !world.resource::<Recorder>().started {
        let food: f64 = world.query::<&Edible>().iter(world).map(|e| e.nutrition.max(0.0) as f64).sum();
        let mut counts = vec![0u32; n_species];
        for s in world.query::<&Species>().iter(world) {
            counts[s.0 .0 as usize] += 1;
        }
        let females = world
            .query::<(&Species, &stats::Sex)>()
            .iter(world)
            .filter(|(_, sex)| matches!(sex, stats::Sex::Female))
            .count() as u32;
        let g0 = grass_counts(world);
        let mut rec = world.resource_mut::<Recorder>();
        rec.started = true;
        rec.females_at_start = females;
        rec.food.initial = food;
        rec.start_counts = counts.clone();
        rec.extinct_at = vec![None; n_species];
        rec.alive_per_species = counts.clone();
        rec.alive = counts.iter().sum();
        rec.samples.push((tick, counts));
        rec.grass_samples.push((tick, g0));
    }

    let mut counts = vec![0u32; n_species];
    let mut bites: Vec<String> = Vec::new();
    for (s, chain) in world.query::<(&Species, &ActionChain)>().iter(world) {
        counts[s.0 .0 as usize] += 1;
        if chain.my_bite.is_some() {
            bites.push(registry_names.get(s.0 .0 as usize).cloned().unwrap_or_default());
        }
    }
    let alive: u32 = counts.iter().sum();
    let grass_now = if tick % sample_every == 0 { Some(grass_counts(world)) } else { None };

    let nan = world
        .query::<(&Transform2, &Stats)>()
        .iter(world)
        .filter(|(t, s)| !(t.pos.x.is_finite() && t.pos.y.is_finite() && t.size.is_finite() && s.0.iter().all(|v| v.is_finite())))
        .count() as u64;

    let entities = world.query_filtered::<Entity, Without<IsResource>>().iter(world).count() as u64;
    let known = world.query::<&Species>().iter(world).count() as u64
        + world.query_filtered::<(), With<Rock>>().iter(world).count() as u64
        + world.query::<&Grass>().iter(world).count() as u64
        + world.query_filtered::<(), With<crate::grass::GrassTop>>().iter(world).count() as u64
        + world.query_filtered::<(), With<Corpse>>().iter(world).count() as u64
        + world.query_filtered::<(), With<Poop>>().iter(world).count() as u64
        + world.query::<&Dna>().iter(world).count() as u64
        // Bevy observers (add_observer) are entities too: made once at start-up, not leaks.
        + world.query_filtered::<(), With<bevy_ecs::observer::Observer>>().iter(world).count() as u64;
    let leaked = entities.saturating_sub(known);

    let physics = world.resource::<PhysicsMetrics>();
    let ms = [
        physics.density_ms + physics.push_ms + physics.motion_ms,
        world.resource::<VisionMetrics>().scan_ms,
        world.resource::<NeedsMetrics>().ms,
        world.resource::<NeedAiMetrics>().ms,
        {
            let p = world.resource::<PathMetrics>();
            p.nav_ms + p.solve_ms
        },
        {
            let a = world.resource::<ActionsMetrics>();
            a.ms_run + a.ms_bite
        },
        world.resource::<DnaMetrics>().ms,
        world.resource::<StatsMetrics>().ms,
    ];
    let no_dna_now = world.resource::<StatsMetrics>().no_dna;
    let live_pop: Vec<u32> = counts.clone();
    let max_entities_now = entities;
    let speed_now = world.resource::<SimSettings>().speed;

    {
        let mut rec = world.resource_mut::<Recorder>();
        rec.alive = alive;
        rec.alive_per_species = live_pop.clone();
        rec.no_dna += no_dna_now as u64;
        rec.nan_count += nan;
        rec.leaked = leaked;
        rec.max_entities = rec.max_entities.max(max_entities_now);
        rec.last_tick = tick;
        if alive > rec.max_pop {
            rec.max_pop = alive;
            rec.max_pop_tick = tick;
        }
        for k in 0..8 {
            rec.ms_sum[k] += ms[k];
            rec.ms_max[k] = rec.ms_max[k].max(ms[k]);
            rec.sec_ms_sum[k] += ms[k];
        }
        rec.ms_ticks += 1;
        rec.sec_ticks += 1;
        for name in bites {
            *rec.food.bites_per_species.entry(name).or_default() += 1;
        }
        // Species born during the run join the lists when they appear (the registry grows).
        if rec.extinct_at.len() < live_pop.len() {
            rec.extinct_at.resize(live_pop.len(), None);
        }
        if rec.ever_alive.len() < live_pop.len() {
            rec.ever_alive.resize(live_pop.len(), false);
        }
        for (k, c) in live_pop.iter().enumerate() {
            if *c > 0 {
                rec.ever_alive[k] = true;
            }
            let founder = rec.start_counts.get(k).copied().unwrap_or(0) > 0;
            if rec.started && *c == 0 && (founder || rec.ever_alive[k]) && rec.extinct_at[k].is_none() {
                rec.extinct_at[k] = Some(tick);
                rec.log.push(format!("t={:.1} {} is extinct", tick as f64 / TICK_HZ, registry_names.get(k).cloned().unwrap_or_default()));
            }
        }
        if let Some(g) = grass_now {
            rec.samples.push((tick, live_pop.clone()));
            rec.grass_samples.push((tick, g));
        }
    }

    if tick > 0 && tick % TICK_HZ as u64 == 0 {
        let line = live_line(world, tick, &counts, &registry_names, speed_now);
        world.resource_mut::<Recorder>().lines.push(line);
    }
}

fn live_line(world: &mut World, tick: u64, counts: &[u32], names: &[String], speed: f64) -> String {
    let grass = grass_counts(world);
    let food: f64 = world.query::<&Edible>().iter(world).map(|e| e.nutrition.max(0.0) as f64).sum();
    let (fps, achieved) = {
        let log = world.resource::<FrameLog>();
        let last_end = log.frames.last().map(|f| f.end_s).unwrap_or(0.0);
        let window: Vec<&FrameRec> = log.frames.iter().rev().take_while(|f| f.end_s > last_end - 1.0).collect();
        let frames = window.len() as f64;
        let span = window.last().map(|f| last_end - f.end_s + window.last().map(|_| 0.0).unwrap_or(0.0)).unwrap_or(0.0);
        let ticks: u64 = window.iter().map(|f| f.ticks as u64).sum();
        let span = span.max(1e-6);
        (frames / span, ticks as f64 / TICK_HZ / span)
    };
    let mut rec = world.resource_mut::<Recorder>();
    let pop: BTreeMap<String, u32> = names.iter().cloned().zip(counts.iter().copied()).collect();
    let ms: BTreeMap<String, f64> = MS_GROUPS
        .iter()
        .enumerate()
        .map(|(k, g)| (g.to_string(), if rec.sec_ticks == 0 { 0.0 } else { rec.sec_ms_sum[k] / rec.sec_ticks as f64 }))
        .collect();
    let line = serde_json::json!({
        "t": tick / TICK_HZ as u64,
        "tick": tick,
        "pop": pop,
        "grass": { "algae": grass[0], "weed": grass[1] },
        "births": rec.births,
        "deaths": { "health": rec.deaths_cause.get("health").copied().unwrap_or(0), "starved": rec.deaths_cause.get("starved").copied().unwrap_or(0) },
        "food": (food * 10.0).round() / 10.0,
        "fps": (fps * 10.0).round() / 10.0,
        "speed": (achieved * 100.0).round() / 100.0,
        "requested_speed": speed,
        "ms": ms,
    });
    rec.sec_ms_sum = [0.0; 8];
    rec.sec_ticks = 0;
    line.to_string()
}

