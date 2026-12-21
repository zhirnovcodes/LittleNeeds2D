//! Bacteria: thins out the creatures when the sim is too slow or the pond too crowded. One bacteria lives at a time.
//! It removes the DNA of a random share of the creatures the moment it appears, stays for life_s sim seconds, then
//! dies. While it lives nothing can start another one. A creature without DNA dies at its next DNA check (stats).

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use ln_core::{SimRng, SimTick, TICK_HZ};
use serde::{Deserialize, Serialize};
use stats::{Dead, DnaRef, Stats};

use crate::metrics::{FrameLog, Recorder};

/// Below this FPS a bacteria appears with this chance per FPS reading (one per wall second), with this power. The lowest
/// matching `below` counts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FpsStep {
    pub below: f64,
    pub power: f64,
    /// 0..=1. Left out of a file: 1 (always).
    #[serde(default = "always")]
    pub chance: f64,
}

fn always() -> f64 {
    1.0
}

/// From this many living creatures a bacteria appears with this chance per check. The highest matching `from` counts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PopulationStep {
    pub from: u32,
    pub chance: f64,
    pub power: f64,
}

/// The scenario's `bacteria` group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BacteriaCfg {
    pub enabled: bool,
    /// Share of the DNAs killed at power 1.
    pub kill_share: f64,
    /// Sim seconds between two population checks.
    pub check_s: f64,
    /// Sim seconds a bacteria lives after it has killed.
    pub life_s: f64,
    /// Sim seconds at the start of the game in which no bacteria starts, whatever the FPS or the population.
    pub start_grace_s: f64,
    /// Wall seconds at the start whose FPS is not judged (the start-up bake).
    pub fps_grace_s: f64,
    /// Empty: FPS never starts a bacteria.
    pub fps: Vec<FpsStep>,
    /// Empty: the population never starts a bacteria.
    pub population: Vec<PopulationStep>,
}

impl Default for BacteriaCfg {
    fn default() -> Self {
        let f = |below, power, chance| FpsStep { below, power, chance };
        let p = |from, chance, power| PopulationStep { from, chance, power };
        Self {
            enabled: true,
            kill_share: 0.1,
            check_s: 3.0,
            life_s: 3.0,
            start_grace_s: 10.0,
            fps_grace_s: 5.0,
            fps: vec![f(20.0, 0.5, 0.15), f(15.0, 0.8, 0.3), f(10.0, 1.0, 0.6)],
            population: vec![p(1000, 0.2, 0.1), p(2000, 0.6, 0.2), p(4000, 0.8, 0.5), p(6000, 1.0, 1.0)],
        }
    }
}

impl BacteriaCfg {
    /// Range checks. The message names the field.
    pub fn validate(&self) -> Result<(), String> {
        let share = |name: String, v: f64| {
            if (0.0..=1.0).contains(&v) { Ok(()) } else { Err(format!("{name}: must be between 0 and 1 (got {v})")) }
        };
        share("bacteria.kill_share".into(), self.kill_share)?;
        if !(self.check_s.is_finite() && self.check_s > 0.0) {
            return Err(format!("bacteria.check_s: must be above 0 (got {})", self.check_s));
        }
        for (name, v) in [("life_s", self.life_s), ("start_grace_s", self.start_grace_s), ("fps_grace_s", self.fps_grace_s)] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("bacteria.{name}: must be 0 or more (got {v})"));
            }
        }
        for (i, s) in self.fps.iter().enumerate() {
            if !(s.below.is_finite() && s.below > 0.0) {
                return Err(format!("bacteria.fps[{i}].below: must be above 0 (got {})", s.below));
            }
            share(format!("bacteria.fps[{i}].power"), s.power)?;
            share(format!("bacteria.fps[{i}].chance"), s.chance)?;
        }
        for (i, s) in self.population.iter().enumerate() {
            share(format!("bacteria.population[{i}].chance"), s.chance)?;
            share(format!("bacteria.population[{i}].power"), s.power)?;
        }
        Ok(())
    }

    /// The power for an FPS reading. None: fast enough.
    pub fn fps_power(&self, fps: f64) -> Option<f64> {
        self.fps_step(fps).map(|(_, p)| p)
    }

    /// (chance, power) for an FPS reading. None: fast enough.
    pub fn fps_step(&self, fps: f64) -> Option<(f64, f64)> {
        self.fps.iter().filter(|s| fps < s.below).min_by(|a, b| a.below.total_cmp(&b.below)).map(|s| (s.chance, s.power))
    }

    /// (chance, power) for a population. None: not crowded.
    pub fn population_step(&self, n: u32) -> Option<(f64, f64)> {
        self.population.iter().filter(|s| n >= s.from).max_by_key(|s| s.from).map(|s| (s.chance, s.power))
    }

    /// DNAs to kill out of `n` at this power: the rounded share, at least 1.
    pub fn kills(&self, n: usize, power: f64) -> usize {
        let share = self.kill_share * power;
        if n == 0 || share <= 0.0 {
            return 0;
        }
        ((n as f64 * share).round() as usize).clamp(1, n)
    }
}

/// What made a bacteria appear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    Fps(f64),
    Population(u32),
}

/// The report's `bacteria` block: kills and events by cause, and the highest FPS and population that caused one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BacteriaReport {
    pub killed_fps: u64,
    pub killed_population: u64,
    pub events_fps: u64,
    pub events_population: u64,
    /// 0 when FPS never caused one.
    pub max_fps: f64,
    /// 0 when the population never caused one.
    pub max_population: u32,
}

impl BacteriaReport {
    pub fn add(&mut self, cause: Cause, killed: u64) {
        match cause {
            Cause::Fps(fps) => {
                self.events_fps += 1;
                self.killed_fps += killed;
                self.max_fps = self.max_fps.max((fps * 10.0).round() / 10.0);
            }
            Cause::Population(n) => {
                self.events_population += 1;
                self.killed_population += killed;
                self.max_population = self.max_population.max(n);
            }
        }
    }
}

#[derive(Resource, Clone, Debug)]
pub struct Bacteria {
    pub cfg: BacteriaCfg,
    /// The living bacteria dies at this tick. None: there is none.
    pub until: Option<u64>,
    /// What started the living (or the last) bacteria.
    pub cause: Option<Cause>,
    pub report: BacteriaReport,
    seed: u64,
}

impl Bacteria {
    pub fn new(cfg: BacteriaCfg, seed: u64) -> Self {
        Self { cfg, until: None, cause: None, report: BacteriaReport::default(), seed }
    }

    /// Whether one lives at this tick: what started it, else None.
    pub fn living(&self, tick: u64) -> Option<Cause> {
        self.until.filter(|&t| tick < t).and(self.cause)
    }

    /// Whether a bacteria appears on this tick, why, and its power. `fps` is a new FPS reading, if there is one: below a
    /// step it starts one with the step's chance. FPS goes first. Nothing appears while one lives, nor in the first
    /// start_grace_s sim seconds.
    pub fn appears(&mut self, tick: u64, fps: Option<f64>, population: u32, rng: &mut SimRng) -> Option<(Cause, f64)> {
        if !self.cfg.enabled {
            return None;
        }
        if self.until.is_some_and(|t| tick < t) {
            return None;
        }
        self.until = None;
        if tick < ticks(self.cfg.start_grace_s) {
            return None;
        }
        let slow = fps.and_then(|f| {
            let (chance, power) = self.cfg.fps_step(f)?;
            ((rng.next_f32() as f64) < chance).then_some((Cause::Fps(f), power))
        });
        let found = slow.or_else(|| {
            if tick == 0 || tick % ticks(self.cfg.check_s).max(1) != 0 {
                return None;
            }
            let (chance, power) = self.cfg.population_step(population)?;
            ((rng.next_f32() as f64) < chance).then_some((Cause::Population(population), power))
        });
        if let Some((cause, _)) = found {
            self.until = Some(tick + ticks(self.cfg.life_s));
            self.cause = Some(cause);
        }
        found
    }
}

fn ticks(s: f64) -> u64 {
    (s * TICK_HZ).round() as u64
}

/// The FPS per whole wall second, like the watchdog's. Each reading is handed out once.
#[derive(Resource, Default, Clone, Debug)]
pub struct FpsMeter {
    /// Start of the current window: (wall s, frames).
    mark: Option<(f64, u64)>,
    last_s: f64,
    pub reading: Option<f64>,
}

/// A longer gap than this between two frames is a stopped page (a hidden browser tab), not a slow sim.
const GAP_S: f64 = 2.0;

impl FpsMeter {
    /// Feeds the wall seconds since the first frame and the cumulative frame count, once per frame.
    pub fn feed(&mut self, wall_s: f64, frames: u64, grace_s: f64) {
        let gap = wall_s - self.last_s > GAP_S;
        self.last_s = wall_s;
        let Some((t0, f0)) = self.mark.filter(|_| !gap) else {
            self.mark = Some((wall_s, frames));
            self.reading = None;
            return;
        };
        let span = wall_s - t0;
        if span < 1.0 {
            return;
        }
        self.mark = Some((wall_s, frames));
        self.reading = (t0 >= grace_s).then(|| frames.saturating_sub(f0) as f64 / span);
    }
}

/// Last, after the frame is logged.
pub fn fps_meter_system(log: Res<FrameLog>, bacteria: Res<Bacteria>, mut meter: ResMut<FpsMeter>) {
    if let Some(f) = log.frames.last() {
        meter.feed(f.end_s, log.frames.len() as u64, bacteria.cfg.fps_grace_s);
    }
}

/// SimSet::Lifecycle, after the sim's other systems. The bacteria kills on the tick it appears.
pub fn bacteria_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut meter: ResMut<FpsMeter>,
    mut bacteria: ResMut<Bacteria>,
    mut rec: ResMut<Recorder>,
    creatures: Query<Option<&DnaRef>, (With<Stats>, Without<Dead>)>,
    exists: Query<()>,
) {
    let fps = meter.reading.take();
    let mut rng = SimRng::derive(bacteria.seed ^ tick.0.wrapping_mul(0x9E37_79B9_7F4A_7C15), 0);
    let population = creatures.iter().count() as u32;
    let Some((cause, power)) = bacteria.appears(tick.0, fps, population, &mut rng) else { return };
    // Creatures whose DNA is already gone are dying: they can't be killed again.
    let mut dnas: Vec<Entity> = creatures.iter().flatten().map(|d| d.0).filter(|&d| exists.contains(d)).collect();
    let n = bacteria.cfg.kills(dnas.len(), power);
    for k in 0..n {
        let j = rng.range_u32(k as u32, dnas.len() as u32) as usize;
        dnas.swap(k, j);
        commands.entity(dnas[k]).despawn();
    }
    bacteria.report.add(cause, n as u64);
    let why = match cause {
        Cause::Fps(f) => format!("{f:.1} FPS"),
        Cause::Population(p) => format!("population {p}"),
    };
    rec.log.push(format!("t={:.1} bacteria ({why}, power {power}) killed {n} DNA", tick.0 as f64 / TICK_HZ));
}
