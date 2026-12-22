//! Bacteria: thins out the creatures when the sim is too slow or the pond too crowded. One bacteria lives at a time.
//! It removes the DNA of a random share of the creatures the moment it appears, stays for life_s sim seconds, then
//! dies. While it lives nothing can start another one. A creature without DNA dies at its next DNA check (stats).
//!
//! "Too slow" is judged on the map time, not on the FPS: the average wall ms per tick that the colour map and the
//! physics took in a wall second (see `map_load`). The FPS depends on the time speed and on rendering, the map time
//! does not. It must stay above the lowest `slow` step for `slow_hold_s` wall seconds in a row before a slow bacteria can
//! appear.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use ln_core::{SimRng, SimTick, TICK_HZ};
use serde::{Deserialize, Serialize};
use stats::{Dead, DnaRef, Stats};

use crate::map_load::{MapMeter, MapReading};
use crate::metrics::{FrameLog, Recorder};

/// From this map time (average wall ms per tick of colour map + physics over a wall second) a bacteria appears with this
/// chance per reading (one per wall second), with this power. The highest matching `above_ms` counts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlowStep {
    pub above_ms: f64,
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
    /// Wall seconds at the start whose map time is not judged (the start-up bake).
    pub slow_grace_s: f64,
    /// Wall seconds the map time must stay above the lowest step, in a row, before a slow bacteria can appear. The
    /// count restarts when it drops back (or a hidden tab gives a gap).
    pub slow_hold_s: f64,
    /// Empty: the map time never starts a bacteria.
    pub slow: Vec<SlowStep>,
    /// Empty: the population never starts a bacteria.
    pub population: Vec<PopulationStep>,
}

impl Default for BacteriaCfg {
    fn default() -> Self {
        let f = |above_ms, power, chance| SlowStep { above_ms, power, chance };
        let p = |from, chance, power| PopulationStep { from, chance, power };
        Self {
            enabled: true,
            kill_share: 0.1,
            check_s: 3.0,
            life_s: 3.0,
            start_grace_s: 10.0,
            slow_grace_s: 5.0,
            slow_hold_s: 5.0,
            // Typical map time is 5-10 ms per tick; one tick has 33 ms at x1.
            slow: vec![f(15.0, 0.5, 0.15), f(22.0, 0.8, 0.3), f(30.0, 1.0, 0.6)],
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
        for (name, v) in [("life_s", self.life_s), ("start_grace_s", self.start_grace_s), ("slow_grace_s", self.slow_grace_s), ("slow_hold_s", self.slow_hold_s)] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(format!("bacteria.{name}: must be 0 or more (got {v})"));
            }
        }
        for (i, s) in self.slow.iter().enumerate() {
            if !(s.above_ms.is_finite() && s.above_ms > 0.0) {
                return Err(format!("bacteria.slow[{i}].above_ms: must be above 0 (got {})", s.above_ms));
            }
            share(format!("bacteria.slow[{i}].power"), s.power)?;
            share(format!("bacteria.slow[{i}].chance"), s.chance)?;
        }
        for (i, s) in self.population.iter().enumerate() {
            share(format!("bacteria.population[{i}].chance"), s.chance)?;
            share(format!("bacteria.population[{i}].power"), s.power)?;
        }
        Ok(())
    }

    /// The power for a map time in ms per tick. None: fast enough.
    pub fn slow_power(&self, ms: f64) -> Option<f64> {
        self.slow_step(ms).map(|(_, p)| p)
    }

    /// (chance, power) for a map time in ms per tick. None: fast enough.
    pub fn slow_step(&self, ms: f64) -> Option<(f64, f64)> {
        self.slow.iter().filter(|s| ms >= s.above_ms).max_by(|a, b| a.above_ms.total_cmp(&b.above_ms)).map(|s| (s.chance, s.power))
    }

    /// The lowest `above_ms` of the steps: the map time from which the hold timer runs. None: no steps.
    pub fn slow_floor(&self) -> Option<f64> {
        self.slow.iter().map(|s| s.above_ms).min_by(f64::total_cmp)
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
    /// The map time in ms per tick.
    Slow(f64),
    Population(u32),
}

/// The report's `bacteria` block: kills and events by cause, and the highest map time and population that caused one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BacteriaReport {
    #[serde(alias = "killed_fps")]
    pub killed_slow: u64,
    pub killed_population: u64,
    #[serde(alias = "events_fps")]
    pub events_slow: u64,
    pub events_population: u64,
    /// The highest map time (ms per tick) that caused one; 0 when the map time never did.
    pub max_ms: f64,
    /// 0 when the population never caused one.
    pub max_population: u32,
}

impl BacteriaReport {
    pub fn add(&mut self, cause: Cause, killed: u64) {
        match cause {
            Cause::Slow(ms) => {
                self.events_slow += 1;
                self.killed_slow += killed;
                self.max_ms = self.max_ms.max((ms * 10.0).round() / 10.0);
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
    /// Wall second where the map time went above the lowest step and stayed there.
    slow_since: Option<f64>,
    seed: u64,
}

impl Bacteria {
    pub fn new(cfg: BacteriaCfg, seed: u64) -> Self {
        Self { cfg, until: None, cause: None, report: BacteriaReport::default(), slow_since: None, seed }
    }

    /// Feeds the map meter's newest reading (None: no new one) and whether the meter saw a gap. Returns the reading's map
    /// time when it is above the lowest step and has been for `slow_hold_s` wall seconds; else None. A reading below the
    /// lowest step, or a gap, restarts the hold.
    pub fn slow_check(&mut self, reading: Option<MapReading>, gap: bool) -> Option<f64> {
        if gap || !self.cfg.enabled {
            self.slow_since = None;
        }
        let r = reading?;
        let floor = self.cfg.slow_floor().filter(|_| self.cfg.enabled);
        if floor.is_none_or(|f| r.ms < f) {
            self.slow_since = None;
            return None;
        }
        let since = *self.slow_since.get_or_insert(r.start_s);
        (r.end_s - since >= self.cfg.slow_hold_s - 1e-9).then_some(r.ms)
    }

    /// Whether one lives at this tick: what started it, else None.
    pub fn living(&self, tick: u64) -> Option<Cause> {
        self.until.filter(|&t| tick < t).and(self.cause)
    }

    /// Whether a bacteria appears on this tick, why, and its power. `slow` is a held map time (from `slow_check`), if
    /// there is one: at a step it starts one with the step's chance. The map time goes first. Nothing appears while one lives, nor in the first
    /// start_grace_s sim seconds.
    pub fn appears(&mut self, tick: u64, slow: Option<f64>, population: u32, rng: &mut SimRng) -> Option<(Cause, f64)> {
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
        let slow = slow.and_then(|ms| {
            let (chance, power) = self.cfg.slow_step(ms)?;
            ((rng.next_f32() as f64) < chance).then_some((Cause::Slow(ms), power))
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

/// Last, after the frame is logged.
pub fn map_meter_system(log: Res<FrameLog>, bacteria: Res<Bacteria>, mut meter: ResMut<MapMeter>) {
    if let Some(f) = log.frames.last() {
        meter.feed(f.end_s, bacteria.cfg.slow_grace_s);
    }
}

/// SimSet::Lifecycle, after the sim's other systems. The bacteria kills on the tick it appears.
pub fn bacteria_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut meter: ResMut<MapMeter>,
    mut bacteria: ResMut<Bacteria>,
    mut rec: ResMut<Recorder>,
    creatures: Query<Option<&DnaRef>, (With<Stats>, Without<Dead>)>,
    exists: Query<()>,
) {
    let (reading, gap) = (meter.reading.take(), std::mem::take(&mut meter.gap));
    let slow = bacteria.slow_check(reading, gap);
    let mut rng = SimRng::derive(bacteria.seed ^ tick.0.wrapping_mul(0x9E37_79B9_7F4A_7C15), 0);
    let population = creatures.iter().count() as u32;
    let Some((cause, power)) = bacteria.appears(tick.0, slow, population, &mut rng) else { return };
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
        Cause::Slow(ms) => format!("maps {ms:.1} ms per tick"),
        Cause::Population(p) => format!("population {p}"),
    };
    rec.log.push(format!("t={:.1} bacteria ({why}, power {power}) killed {n} DNA", tick.0 as f64 / TICK_HZ));
}
