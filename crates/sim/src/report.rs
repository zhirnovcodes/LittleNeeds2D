//! The run report: built from the Recorder, FrameLog and the world at the end of a run. Also the curve
//! simplification (Visvalingam–Whyatt), the config id, the run folder, and index.csv (read and write).

use std::collections::{BTreeMap, BinaryHeap};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use bevy_ecs::world::World;
use ln_core::{Lod, SimTick, TexRect, TICK_HZ};
use lod::LodState;
use maps::{Edible, MapsMetrics};
use dna::DnaMetrics;
use dna::species::SpeciesRegistry;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::grass::{GrassKind, GrassMetrics};
use crate::input::{save_input, Inline};
use crate::metrics::{FrameLog, LifeStat, Recorder, ACTION_NAMES, FAIL_NAMES, MS_GROUPS, SUB_NAMES};
use crate::scenario::{flatten, Scenario, SimError};
use crate::score::Score;
use crate::watchdog::Stop;

/// Set when the map-time watchdog stopped the run (spec 12.4). at_sim_s is the sim time of the stop.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stopped {
    pub reason: String,
    pub at_sim_s: f64,
    pub at_wall_s: f64,
    /// Map ms per tick (colour map + physics) of each wall second of the slow stretch. Old reports hold FPS here.
    #[serde(alias = "fps_window")]
    pub ms_window: Vec<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeciesOutcome {
    pub start: u32,
    pub end: u32,
    pub extinct_at_s: Option<f64>,
}

/// One species that died out: its name, the sim second it hit 0, and whether it was a founder (in the scenario at
/// the start) or born during the run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extinction {
    pub species: String,
    pub at_s: f64,
    pub founder: bool,
}

/// The extinctions of a run, sorted by time (ties by name). `start[k]` is the count at the start (0 for a species
/// born during the run), `extinct_at[k]` the tick it hit 0. Species names are indexed like both slices.
pub fn extinctions_from(names: &[String], start: &[u32], extinct_at: &[Option<u64>]) -> Vec<Extinction> {
    let mut out: Vec<Extinction> = names
        .iter()
        .enumerate()
        .filter_map(|(k, name)| {
            let tick = extinct_at.get(k).copied().flatten()?;
            Some(Extinction {
                species: name.clone(),
                at_s: tick as f64 / TICK_HZ,
                founder: start.get(k).copied().unwrap_or(0) > 0,
            })
        })
        .collect();
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s).then_with(|| a.species.cmp(&b.species)));
    out
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Population {
    pub start: u32,
    pub end: u32,
    pub max: u32,
    pub max_at_s: f64,
    pub mean_second_half: f64,
    /// Coefficient of variation (std / mean) of the total over the second half.
    pub cv_second_half: f64,
    /// final / start.
    pub ratio: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lifespans {
    pub all: LifeStat,
    pub born: LifeStat,
    pub founders: LifeStat,
    pub per_species: BTreeMap<String, LifeStat>,
    pub alive_at_end: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pregnancies {
    pub mothers: u32,
    pub females_at_start: u32,
    pub conceptions: u64,
    pub rejected: u64,
    /// Sprays by a male without DNA.
    pub failed_sprays: u64,
    /// Takes that failed on DNA (the female's, or the sample's father).
    pub failed_takes: u64,
    /// Female-tries where no sample passed its roll.
    pub missed_takes: u64,
    /// Births that failed on DNA (the mother's, or the fetus's).
    pub failed_births: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewSpecies {
    pub name: String,
    pub parents: [String; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kids {
    pub births: u64,
    pub per_species: BTreeMap<String, u64>,
    pub max_generation: u32,
    pub new_species: Vec<NewSpecies>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Actions {
    pub starts: BTreeMap<String, u64>,
    pub success: u64,
    pub fail: BTreeMap<String, u64>,
    pub canceled: u64,
    pub forced: u64,
    pub skipped: BTreeMap<String, u64>,
    pub cancel_timeouts: u64,
    pub bites: u64,
    pub kills: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub max_mb: f64,
    pub final_mb: f64,
    pub max_entities: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fps {
    /// Best whole wall second.
    pub max: f64,
    pub avg: f64,
    /// Worst whole wall second.
    pub worst: f64,
    pub p99_frame_ms: f64,
    /// Sim seconds per wall second.
    pub achieved_speed: f64,
    /// FPS per wall second, simplified.
    pub curve: Vec<[f64; 2]>,
    /// Map time (what the bacteria and the watchdog judge): ms per tick of the colour map + the physics, over the run.
    pub map_ms_avg: f64,
    /// The worst whole wall second's map ms per tick.
    pub map_ms_max: f64,
    /// The colour map's and the physics' share of map_ms_avg (ms per tick each).
    pub color_ms_avg: f64,
    pub physics_ms_avg: f64,
    /// Map ms per tick per wall second, simplified.
    pub map_ms_curve: Vec<[f64; 2]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deaths {
    pub total: u64,
    pub by_cause: BTreeMap<String, u64>,
    pub by_species: BTreeMap<String, u64>,
    pub poop_dropped: u64,
    /// Deaths from the DNA check (their cause is also in by_cause as health). Should be 0 in a normal run.
    pub no_dna: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Food {
    pub initial: f64,
    pub spawned: f64,
    pub regrown: f64,
    pub decayed: f64,
    /// initial + spawned + regrown − decayed − left at the end: the nutrition the creatures ate.
    pub eaten: f64,
    pub left_at_end: f64,
    /// Bites per species (a bite is one action step on food or a creature).
    pub bites_per_species: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ms {
    pub mean: f64,
    pub max: f64,
}

/// Grass over the run: the end counts and cover per kind (keys "algae" and "weed"), the seeding and death counts,
/// and the total grass count over time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grass {
    pub final_count: BTreeMap<String, u32>,
    /// Share of the world area under each kind's footprints at the end.
    pub final_cover: BTreeMap<String, f64>,
    pub seeded: u64,
    pub seed_blocked: u64,
    pub died_old: u64,
    pub eaten: u64,
    pub curve: Vec<[f64; 2]>,
}

/// Everything measured in one run. Stored as the "output" of report.json.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunReport {
    pub seed_used: u64,
    pub requested_s: f64,
    pub requested_speed: f64,
    pub sim_s: f64,
    /// "extinction", "time" or "low_fps" (the name is kept for old reports: it means the map-time watchdog stopped it).
    pub ended_by: String,
    /// Only when the watchdog stopped the run.
    pub stopped: Option<Stopped>,
    pub life_lasted_s: f64,
    pub species_at_start: u32,
    pub species_alive_end: u32,
    pub species: BTreeMap<String, SpeciesOutcome>,
    /// Every species that hit 0 during the run, by time. `founder` tells the scenario's species from born ones.
    pub extinctions: Vec<Extinction>,
    pub grass: Grass,
    pub curve: Vec<[f64; 2]>,
    pub curves: BTreeMap<String, Vec<[f64; 2]>>,
    pub population: Population,
    pub lifespans: Lifespans,
    pub pregnancies: Pregnancies,
    pub kids: Kids,
    pub actions: Actions,
    pub memory: Memory,
    pub fps: Fps,
    pub deaths: Deaths,
    pub food: Food,
    pub ms: BTreeMap<String, Ms>,
    pub nan_count: u64,
    pub leaked_entities: u64,
    pub wall_s: f64,
    /// Threads of this sim (runner::SIM_THREADS). Runs written before this field read 0: they used every thread.
    pub threads: u32,
    pub lod: LodReport,
    pub bacteria: crate::bacteria::BacteriaReport,
}

/// The level of detail of a run: the zoom shift, the cells whose finest level is each level, the map memory per
/// level, and the overflow counts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LodReport {
    /// How many levels the zoom coarsens everything (0..=3).
    pub shift: u8,
    /// World cells whose finest level is 0, 1, 2 and 3. The sum is w x h.
    pub cells: [u64; 4],
    /// Map memory per level, MiB: every map plus the DNA samples.
    pub map_mb: [f64; 4],
    /// Static map entries that did not fit their texel's slots.
    pub static_overflow: u32,
    /// DNA samples in the overflow lists at the end.
    pub dna_overflow: u64,
    /// DNA samples dropped because an overflow list was full (cumulative).
    pub dna_lost: u32,
}

/// Visvalingam–Whyatt: removes, one at a time, the point that makes the smallest triangle with its neighbours,
/// until `nodes` points remain. The first, last, global min and global max are never removed.
pub fn simplify_curve(pts: &[[f64; 2]], nodes: usize) -> Vec<[f64; 2]> {
    let n = pts.len();
    if n <= nodes || n < 4 || nodes < 4 {
        return pts.to_vec();
    }
    let mut protected = vec![false; n];
    protected[0] = true;
    protected[n - 1] = true;
    let (mut imin, mut imax) = (0usize, 0usize);
    for (i, p) in pts.iter().enumerate() {
        if p[1] < pts[imin][1] {
            imin = i;
        }
        if p[1] > pts[imax][1] {
            imax = i;
        }
    }
    protected[imin] = true;
    protected[imax] = true;

    let area = |i: usize, prev: usize, next: usize| -> f64 {
        let (a, b, c) = (pts[prev], pts[i], pts[next]);
        0.5 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1])).abs()
    };
    let mut prev: Vec<usize> = (0..n).map(|i| i.saturating_sub(1)).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1).min(n - 1)).collect();
    let mut alive = vec![true; n];
    let mut version = vec![0u64; n];
    let mut heap = BinaryHeap::new();
    for i in 1..n - 1 {
        let a = if protected[i] { f64::INFINITY } else { area(i, prev[i], next[i]) };
        heap.push(Reverse((a.to_bits(), i, 0u64)));
    }
    let mut count = n;
    while count > nodes {
        let Some(Reverse((bits, i, ver))) = heap.pop() else { break };
        if !alive[i] || ver != version[i] {
            continue;
        }
        if f64::from_bits(bits).is_infinite() {
            break;
        }
        alive[i] = false;
        let (p, q) = (prev[i], next[i]);
        next[p] = q;
        prev[q] = p;
        count -= 1;
        for j in [p, q] {
            if j == 0 || j == n - 1 || protected[j] {
                continue;
            }
            version[j] += 1;
            let a = area(j, prev[j], next[j]);
            heap.push(Reverse((a.to_bits(), j, version[j])));
        }
    }
    (0..n).filter(|&i| alive[i]).map(|i| pts[i]).collect()
}

fn mean_std(xs: &[f64]) -> (f64, f64) {
    if xs.is_empty() {
        return (0.0, 0.0);
    }
    let m = xs.iter().sum::<f64>() / xs.len() as f64;
    let v = xs.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / xs.len() as f64;
    (m, v.sqrt())
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// The report of a finished run. `ended_by_extinction` is true when the run stopped at the last creature's death;
/// `stop` is set when the FPS watchdog stopped it. A watchdog stop counts as lived until the stop, so survival drops.
pub fn build_report(world: &mut World, s: &Scenario, wall_s: f64, ended_by_extinction: bool, stop: Option<Stop>) -> RunReport {
    let tick = world.resource::<SimTick>().0;
    let names: Vec<String> = world.resource::<SpeciesRegistry>().iter().map(|i| i.name.clone()).collect();
    let dna = *world.resource::<DnaMetrics>();
    let lod = lod_report(world);
    let food_left: f64 = world.query::<&Edible>().iter(world).map(|e| e.nutrition.max(0.0) as f64).sum();
    let alive_at_end: u32 = world.resource::<Recorder>().alive;
    let rec = world.resource::<Recorder>();
    let log = world.resource::<FrameLog>();
    let world_meter = world.resource::<crate::map_load::MapMeter>();

    let sim_s = tick as f64 / TICK_HZ;
    let duration = s.run.seconds;
    let life_lasted = if ended_by_extinction {
        rec.last_death.map(|t| t as f64 / TICK_HZ).unwrap_or(0.0)
    } else if stop.is_some() {
        sim_s
    } else {
        duration
    };
    let ended_by = if stop.is_some() {
        "low_fps"
    } else if ended_by_extinction {
        "extinction"
    } else {
        "time"
    };
    let stopped = stop.map(|st| Stopped { reason: st.reason, at_sim_s: sim_s, at_wall_s: st.at_wall_s, ms_window: st.ms_window });

    let mut species = BTreeMap::new();
    let mut species_at_start = 0u32;
    let mut species_alive_end = 0u32;
    for (k, name) in names.iter().enumerate() {
        let start = rec.start_counts.get(k).copied().unwrap_or(0);
        let end = rec.alive_per_species.get(k).copied().unwrap_or(0);
        if start > 0 {
            species_at_start += 1;
        }
        if end > 0 {
            species_alive_end += 1;
        }
        species.insert(
            name.clone(),
            SpeciesOutcome { start, end, extinct_at_s: rec.extinct_at.get(k).copied().flatten().map(|t| t as f64 / TICK_HZ) },
        );
    }

    let start_v: Vec<u32> = (0..names.len()).map(|k| rec.start_counts.get(k).copied().unwrap_or(0)).collect();
    let extinct_v: Vec<Option<u64>> = (0..names.len()).map(|k| rec.extinct_at.get(k).copied().flatten()).collect();
    let extinctions = extinctions_from(&names, &start_v, &extinct_v);

    let nodes = s.run.curve_nodes as usize;
    let total_pts: Vec<[f64; 2]> = rec.samples.iter().map(|(t, c)| [*t as f64 / TICK_HZ, c.iter().sum::<u32>() as f64]).collect();
    let curve = simplify_curve(&total_pts, nodes);
    let mut curves = BTreeMap::new();
    for (k, name) in names.iter().enumerate() {
        let pts: Vec<[f64; 2]> = rec.samples.iter().map(|(t, c)| [*t as f64 / TICK_HZ, c.get(k).copied().unwrap_or(0) as f64]).collect();
        curves.insert(name.clone(), simplify_curve(&pts, nodes));
    }

    let gm = world.resource::<GrassMetrics>().clone();
    let grass_pts: Vec<[f64; 2]> = rec.grass_samples.iter().map(|(t, c)| [*t as f64 / TICK_HZ, (c[0] + c[1]) as f64]).collect();
    let grass = Grass {
        final_count: GrassKind::ALL.iter().map(|k| (k.name().to_string(), gm.count[k.index()])).collect(),
        final_cover: GrassKind::ALL.iter().map(|k| (k.name().to_string(), finite(gm.cover[k.index()] as f64))).collect(),
        seeded: gm.seeded,
        seed_blocked: gm.seed_blocked,
        died_old: gm.died_old,
        eaten: gm.eaten,
        curve: simplify_curve(&grass_pts, nodes),
    };

    let start_total: u32 = rec.samples.first().map(|(_, c)| c.iter().sum()).unwrap_or(0);
    let end_total: u32 = rec.samples.last().map(|(_, c)| c.iter().sum()).unwrap_or(0);
    let half = tick / 2;
    let second: Vec<f64> = rec.samples.iter().filter(|(t, _)| *t >= half).map(|(_, c)| c.iter().sum::<u32>() as f64).collect();
    let (m2, sd2) = mean_std(&second);
    let (max_pop, max_at) = (rec.max_pop, rec.max_pop_tick as f64 / TICK_HZ);
    let population = Population {
        start: start_total,
        end: end_total,
        max: max_pop,
        max_at_s: max_at,
        mean_second_half: finite(m2),
        cv_second_half: if m2 > 0.0 { finite(sd2 / m2) } else { 0.0 },
        ratio: if start_total > 0 { end_total as f64 / start_total as f64 } else { 0.0 },
    };

    let mut fps = frame_stats(&log.frames, nodes);
    add_map_time(&mut fps, world_meter, nodes);
    let ms = MS_GROUPS
        .iter()
        .enumerate()
        .map(|(k, g)| {
            let mean = if rec.ms_ticks > 0 { rec.ms_sum[k] / rec.ms_ticks as f64 } else { 0.0 };
            (g.to_string(), Ms { mean: finite(mean), max: finite(rec.ms_max[k]) })
        })
        .collect();

    let a = &rec.actions;
    let spawned = rec.food.spawned + gm.spawned;
    let regrown = rec.food.regrown + gm.regrown;
    let food_in = rec.food.initial + spawned + regrown - rec.food.decayed;
    let report = RunReport {
        seed_used: s.seed(),
        requested_s: duration,
        requested_speed: s.run.speed,
        sim_s,
        ended_by: ended_by.into(),
        stopped,
        life_lasted_s: life_lasted,
        species_at_start,
        species_alive_end,
        species,
        extinctions,
        grass,
        curve,
        curves,
        population,
        lifespans: Lifespans {
            all: rec.life_all.clone(),
            born: rec.life_born.clone(),
            founders: rec.life_founder.clone(),
            per_species: rec.life_species.clone(),
            alive_at_end,
        },
        pregnancies: Pregnancies {
            mothers: rec.mothers.len() as u32,
            females_at_start: rec.females_at_start,
            conceptions: dna.conceptions,
            rejected: dna.rejected,
            failed_sprays: dna.failed_sprays,
            failed_takes: dna.failed_takes,
            missed_takes: dna.missed_takes,
            failed_births: dna.failed_births,
        },
        kids: Kids {
            births: rec.births,
            per_species: rec.births_species.clone(),
            max_generation: rec.max_generation,
            new_species: rec.new_species.iter().map(|(n, p)| NewSpecies { name: n.clone(), parents: p.clone() }).collect(),
        },
        actions: Actions {
            starts: ACTION_NAMES.iter().enumerate().map(|(k, n)| (n.to_string(), a.starts[k])).collect(),
            success: a.success,
            fail: FAIL_NAMES.iter().enumerate().map(|(k, n)| (n.to_string(), a.fail[k])).collect(),
            canceled: a.canceled,
            forced: a.forced,
            skipped: SUB_NAMES.iter().enumerate().map(|(k, n)| (n.to_string(), a.skipped[k])).collect(),
            cancel_timeouts: a.cancel_timeouts,
            bites: a.bites,
            kills: a.kills,
        },
        memory: Memory { max_mb: finite(log.mem_max_mb), final_mb: finite(log.mem_final_mb), max_entities: rec.max_entities },
        fps,
        deaths: Deaths {
            total: rec.deaths_total,
            by_cause: rec.deaths_cause.clone(),
            by_species: rec.deaths_species.clone(),
            poop_dropped: rec.poop_dropped,
            no_dna: rec.no_dna,
        },
        food: Food {
            initial: finite(rec.food.initial),
            spawned: finite(spawned),
            regrown: finite(regrown),
            decayed: finite(rec.food.decayed),
            eaten: finite(food_in - food_left),
            left_at_end: finite(food_left),
            bites_per_species: rec.food.bites_per_species.clone(),
        },
        ms,
        nan_count: rec.nan_count,
        leaked_entities: rec.leaked,
        wall_s: finite(wall_s),
        threads: crate::runner::SIM_THREADS as u32,
        lod,
        bacteria: world.resource::<crate::bacteria::Bacteria>().report,
    };
    report
}

/// The LOD block. cells[k] = the cells that have level k and not k + 1 (the has_rect areas, which nest).
fn lod_report(world: &World) -> LodReport {
    let st = world.resource::<LodState>();
    let area = |r: TexRect| -> u64 { r.w().max(0) as u64 * r.h().max(0) as u64 };
    let mut cells = [0u64; 4];
    let has: Vec<u64> = Lod::ALL.iter().map(|&l| area(st.has_rect(l))).collect();
    for k in 0..4 {
        let finer = if k < 3 { has[k + 1] } else { 0 };
        cells[k] = has[k].saturating_sub(finer);
    }
    let mut mb = [0f64; 4];
    if let Some(m) = world.get_resource::<MapsMetrics>() {
        let b = &m.bytes;
        for part in [b.colour, b.comfort, b.comfort_base, b.nutrition, b.density, b.push_out] {
            for k in 0..4 {
                mb[k] += part[k] as f64;
            }
        }
    }
    let dna = world.resource::<DnaMetrics>();
    for k in 0..4 {
        mb[k] += dna.bytes_per_level[k] as f64;
    }
    let (static_overflow, dna_overflow, dna_lost) = match world.get_resource::<MapsMetrics>() {
        Some(m) => (m.static_overflow, dna.overflow as u64, dna.dropped),
        None => (0, dna.overflow as u64, dna.dropped),
    };
    LodReport {
        shift: st.shift,
        cells,
        map_mb: mb.map(|b| finite(b / (1024.0 * 1024.0))),
        static_overflow,
        dna_overflow,
        dna_lost,
    }
}

/// FPS figures from the frames: per whole wall second, the best and worst, the average, the p99 frame time.
fn frame_stats(frames: &[crate::metrics::FrameRec], nodes: usize) -> Fps {
    if frames.is_empty() {
        return Fps::default();
    }
    let wall = frames.last().map(|f| f.end_s).unwrap_or(0.0).max(1e-9);
    let ticks: u64 = frames.iter().map(|f| f.ticks as u64).sum();
    let mut buckets: Vec<u32> = vec![0; wall.floor() as usize + 1];
    for f in frames {
        let k = f.end_s.floor() as usize;
        if k < buckets.len() {
            buckets[k] += 1;
        }
    }
    let full: &[u32] = if buckets.len() > 2 { &buckets[1..buckets.len() - 1] } else { &[] };
    let max = full.iter().copied().max().or(buckets.iter().copied().max()).unwrap_or(0) as f64;
    let worst = full.iter().copied().min().unwrap_or(0) as f64;
    let mut ms: Vec<f64> = frames.iter().map(|f| f.ms).collect();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p99 = ms[((ms.len() as f64 * 0.99) as usize).min(ms.len() - 1)];
    let pts: Vec<[f64; 2]> = buckets.iter().enumerate().map(|(k, c)| [k as f64, *c as f64]).collect();
    Fps {
        max,
        avg: finite(frames.len() as f64 / wall),
        worst,
        p99_frame_ms: finite(p99),
        achieved_speed: finite(ticks as f64 / TICK_HZ / wall),
        curve: simplify_curve(&pts, nodes),
        ..Fps::default()
    }
}

/// Fills the map-time fields of the fps block from the map meter: run averages, the worst window, the curve.
pub fn add_map_time(fps: &mut Fps, m: &crate::map_load::MapMeter, nodes: usize) {
    let per_tick = |ms: f64| if m.total_ticks > 0 { finite(ms / m.total_ticks as f64) } else { 0.0 };
    fps.map_ms_avg = per_tick(m.total_ms);
    fps.color_ms_avg = per_tick(m.color_ms);
    fps.physics_ms_avg = per_tick(m.physics_ms);
    fps.map_ms_max = finite(m.history.iter().map(|p| p[1]).fold(0.0, f64::max));
    fps.map_ms_curve = simplify_curve(&m.history, nodes);
}

/// The config id: a short hash of the input without the god seed and the machine. The creature paths are hashed by
/// file name, so the same config on two machines (different absolute paths) shares an id.
pub fn config_id(s: &Scenario) -> String {
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut v {
        map.remove("god_seed");
        map.remove("machine");
        if let Some(Value::Array(items)) = map.get_mut("creatures") {
            for item in items {
                for key in ["mother", "father"] {
                    if let Some(p) = item.get(key).and_then(Value::as_str).map(str::to_string) {
                        let name = Path::new(&p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or(p);
                        item[key] = Value::String(name);
                    }
                }
            }
        }
    }
    let text = v.to_string();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    format!("{:08x}", (h >> 32) as u32 ^ h as u32)
}

/// The local date and time as ("2026_12_12", "12_55_28"): the two levels of a run folder. In the browser: UTC.
pub fn now_local() -> (String, String) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let t = chrono::Local::now();
        (t.format("%Y_%m_%d").to_string(), t.format("%H_%M_%S").to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let s = utc_stamp();
        (s[..10].replace('-', "_"), s[11..].replace('-', "_"))
    }
}

/// The local date-time as "YYYY-MM-DD_HH-MM-SS".
pub fn now_stamp() -> String {
    let (d, t) = now_local();
    format!("{}_{}", d.replace('_', "-"), t.replace('_', "-"))
}

/// A (date, time) pair as the index.csv date column: "2026-12-12 12:55:28".
pub fn date_cell(at: &(String, String)) -> String {
    format!("{} {}", at.0.replace('_', "-"), at.1.replace('_', ":"))
}

/// A new, created folder root/<date>/<time> (root/<date>/<time>_2, _3 … when taken), and its key: the path
/// relative to root with forward slashes, as the folder column of index.csv has it.
pub fn new_folder(root: &Path, at: &(String, String)) -> Result<(PathBuf, String), SimError> {
    let day = root.join(&at.0);
    std::fs::create_dir_all(&day).map_err(|e| SimError(format!("{}: {e}", day.display())))?;
    let mut name = at.1.clone();
    let mut n = 2;
    loop {
        let folder = day.join(&name);
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok((folder, format!("{}/{name}", at.0))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                name = format!("{}_{n}", at.1);
                n += 1;
            }
            Err(e) => return Err(SimError(format!("{}: {e}", folder.display()))),
        }
    }
}

/// The key of a folder under root (relative, forward slashes).
pub fn folder_key(root: &Path, folder: &Path) -> String {
    folder.strip_prefix(root).unwrap_or(folder).components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/")
}

/// The UTC date-time as "YYYY-MM-DD_HH-MM-SS" (used in the browser, where there is no local time zone).
#[allow(dead_code)]
fn utc_stamp() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    #[cfg(target_arch = "wasm32")]
    let secs = 0i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// The folder of the running exe (None when it is not known, as in the browser).
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// The data folder (default chains, searches, scenarios) for an exe in `exe_dir`: exe_dir when it is a package
/// (exe_dir/chains is a directory), else the repository's crates/sim (CARGO_MANIFEST_DIR).
pub fn data_dir_from(exe_dir: Option<&Path>) -> PathBuf {
    match exe_dir {
        Some(d) if d.join("chains").is_dir() => d.to_path_buf(),
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")),
    }
}

/// The runs folder for an exe in `exe_dir`: exe_dir/runs in a package, else runs/user at the workspace root (git-
/// ignored). Test runs made while developing go to runs/examples (pass --runs-dir). Same layout: <date>/<time>/.
pub fn runs_dir_from(exe_dir: Option<&Path>) -> PathBuf {
    match exe_dir {
        Some(d) if d.join("chains").is_dir() => d.join("runs"),
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("runs").join("user"),
    }
}

/// data_dir_from for the running exe.
pub fn data_dir() -> PathBuf {
    data_dir_from(exe_dir().as_deref())
}

/// runs_dir_from for the running exe.
pub fn default_runs_dir() -> PathBuf {
    runs_dir_from(exe_dir().as_deref())
}

/// The sim's version (the workspace version), written into every run's index row and report.json.
pub const SIM_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Index row keys that come before the flattened input: the identity of the run.
pub const ID_COLS: [&str; 7] = ["date", "version", "platform", "computer", "config_id", "god_seed", "folder"];

/// One index.csv row: identity, every input value, every report number, the score and its parts.
pub fn index_row(s: &Scenario, report: &RunReport, score: &Score, folder: &str, date: &str) -> BTreeMap<String, String> {
    let mut row = BTreeMap::new();
    row.insert("date".into(), date.to_string());
    row.insert("version".into(), SIM_VERSION.to_string());
    row.insert("platform".into(), s.machine.platform.clone());
    row.insert("computer".into(), s.machine.computer.clone());
    row.insert("config_id".into(), config_id(s));
    row.insert("god_seed".into(), s.seed().to_string());
    row.insert("folder".into(), folder.to_string());
    let input = serde_json::to_value(s).unwrap_or(Value::Null);
    let mut inp = BTreeMap::new();
    flatten(&input, "", &mut inp);
    for k in ["god_seed", "machine.platform", "machine.computer"] {
        inp.remove(k);
    }
    row.extend(inp.into_iter().map(|(k, v)| (format!("input.{k}"), v)));
    let out = serde_json::to_value(report).unwrap_or(Value::Null);
    let mut o = BTreeMap::new();
    flatten(&out, "", &mut o);
    for (k, v) in o {
        // The extinctions list repeats species.<name>.extinct_at_s: kept out of the index (it would add columns per species).
        if k.starts_with("curve") || k.contains("curves") || k.starts_with("extinctions") {
            continue;
        }
        row.insert(format!("out.{k}"), v);
    }
    let sc = serde_json::to_value(score).unwrap_or(Value::Null);
    let mut sco = BTreeMap::new();
    flatten(&sc, "", &mut sco);
    for (k, v) in sco {
        row.insert(format!("score.{k}"), v);
    }
    row
}

/// Writes the files of one run into `folder` (created): report.json (input + output + score), scenario.ron,
/// metrics.jsonl, report.html and input.json (the input with its species inlined).
pub fn write_files(
    folder: &Path,
    s: &Scenario,
    species: &Inline,
    report: &RunReport,
    score: &Score,
    metrics: &[String],
) -> Result<(), SimError> {
    std::fs::create_dir_all(folder).map_err(|e| SimError(format!("{}: {e}", folder.display())))?;
    let doc = serde_json::json!({ "version": SIM_VERSION, "input": s, "output": report, "score": score });
    let pretty = serde_json::to_string_pretty(&doc).map_err(|e| SimError(e.to_string()))?;
    let ron = ron::ser::to_string_pretty(s, ron::ser::PrettyConfig::default()).map_err(|e| SimError(e.to_string()))?;
    let mut jsonl = metrics.join("\n");
    jsonl.push('\n');
    let html = crate::html::report_html(s, report, score);
    for (file, text) in [("report.json", pretty), ("scenario.ron", ron), ("metrics.jsonl", jsonl), ("report.html", html)] {
        let p = folder.join(file);
        std::fs::write(&p, text).map_err(|e| SimError(format!("{}: {e}", p.display())))?;
    }
    save_input(&folder.join("input.json"), s, species)
}

/// Where a run goes: a new folder root/<date>/<time> (its start time), and a row in root/index.csv with the extra
/// columns (chain, case, search, candidate, mode) added to it.
pub struct RunDest<'a> {
    pub root: &'a Path,
    pub extra: Vec<(String, String)>,
}

/// Writes one run: its files and its index.csv row. `start` is the run's start time from now_local(). Returns the
/// folder.
#[allow(clippy::too_many_arguments)]
pub fn write_run(
    dest: &RunDest,
    label: &str,
    start: &(String, String),
    s: &Scenario,
    species: &Inline,
    report: &RunReport,
    score: &Score,
    metrics: &[String],
) -> Result<PathBuf, SimError> {
    let (folder, key) = new_folder(dest.root, start)?;
    write_files(&folder, s, species, report, score, metrics)?;
    let mut row = index_row(s, report, score, &key, &date_cell(start));
    row.insert("label".into(), label.to_string());
    row.extend(dest.extra.iter().cloned());
    append_index(dest.root, row)?;
    crate::catalog::write_catalog(dest.root)?;
    Ok(folder)
}

pub type Row = BTreeMap<String, String>;

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Parses CSV text with a header line. Quoted cells may hold commas, quotes and line breaks.
pub fn parse_csv(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_q = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_q {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    in_q = false;
                }
            } else {
                cell.push(c);
            }
        } else {
            match c {
                '"' => in_q = true,
                ',' => cur.push(std::mem::take(&mut cell)),
                '\r' => {}
                '\n' => {
                    cur.push(std::mem::take(&mut cell));
                    if !(cur.len() == 1 && cur[0].is_empty()) {
                        rows.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                }
                _ => cell.push(c),
            }
        }
    }
    if !cell.is_empty() || !cur.is_empty() {
        cur.push(cell);
        rows.push(cur);
    }
    if rows.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let header = rows.remove(0);
    (header, rows)
}

/// Reads runs/index.csv as rows of column → value (empty when there is no file).
pub fn read_index(runs_dir: &Path) -> Result<Vec<Row>, SimError> {
    let p = runs_dir.join("index.csv");
    let Ok(text) = std::fs::read_to_string(&p) else { return Ok(Vec::new()) };
    let (header, rows) = parse_csv(&text);
    Ok(rows
        .into_iter()
        .map(|r| header.iter().cloned().zip(r.into_iter().chain(std::iter::repeat(String::new()))).collect())
        .collect())
}

/// Adds a row to runs/index.csv. The header is the id columns, then every other column in name order; the whole
/// file is rewritten, so a row with new columns widens the header and the old rows get empty cells.
pub fn append_index(runs_dir: &Path, row: Row) -> Result<(), SimError> {
    with_index_lock(runs_dir, || {
        let mut rows = read_index(runs_dir)?;
        rows.push(row);
        write_index(runs_dir, &rows)
    })
}

/// Runs f while this process holds the runs folder's lock (.index.lock), so two sims that finish at once cannot lose
/// each other's rows. Windows frees the lock when the process ends. Never nested: f must not take it again.
pub fn with_index_lock<T>(runs_dir: &Path, f: impl FnOnce() -> Result<T, SimError>) -> Result<T, SimError> {
    std::fs::create_dir_all(runs_dir).map_err(|e| SimError(format!("{}: {e}", runs_dir.display())))?;
    let p = runs_dir.join(".index.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&p)
        .map_err(|e| SimError(format!("{}: {e}", p.display())))?;
    file.lock().map_err(|e| SimError(format!("{}: {e}", p.display())))?;
    let out = f();
    drop(file);
    out
}

pub fn write_index(runs_dir: &Path, rows: &[Row]) -> Result<(), SimError> {
    let mut keys: Vec<String> = rows.iter().flat_map(|r| r.keys().cloned()).collect();
    keys.sort();
    keys.dedup();
    let mut header: Vec<String> = ID_COLS.iter().map(|s| s.to_string()).collect();
    header.extend(keys.into_iter().filter(|k| !ID_COLS.contains(&k.as_str())));
    let mut out = header.join(",");
    out.push('\n');
    for r in rows {
        let line: Vec<String> = header.iter().map(|k| csv_cell(r.get(k).map(String::as_str).unwrap_or(""))).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    let p = runs_dir.join("index.csv");
    std::fs::write(&p, out).map_err(|e| SimError(format!("{}: {e}", p.display())))
}
