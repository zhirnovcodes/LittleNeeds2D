//! The ECS systems: thin wrappers over rules.rs. Each sliced system touches creature e on the ticks
//! where in_slice(e.index, n, tick), with dt = n × DT. Death is sent here and only here.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageWriter;
use bevy_ecs::prelude::{Added, Commands, Local, Query, Res, ResMut, Without};
use bevy_platform::time::Instant;
use ln_core::{in_slice, SimRng, SimTick, Transform2, Vec2, VisionResult, DT};
use lod::LodState;
use maps::{ComfortMap, WorldSize};

use crate::components::{Bio, Dangers, Dead, DnaRef, Sex, StatKind, StatRates, Stats, StatsState};
use crate::messages::{DeathCause, Died};
use crate::plugin::{StatsConfig, StatsMetrics};
use crate::rules;

/// Gives every creature that has just gained Stats an empty StatsState.
pub fn attach_system(mut commands: Commands, q: Query<Entity, (Added<Stats>, Without<StatsState>)>) {
    for e in &q {
        commands.entity(e).insert(StatsState::default());
    }
}

/// Clears this tick's metrics.
pub fn begin_tick(mut m: ResMut<StatsMetrics>) {
    *m = StatsMetrics::default();
}

pub fn safety_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<StatsMetrics>,
    mut q: Query<(Entity, &mut Stats, &StatRates, Option<&Dangers>, Option<&VisionResult>), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.safety.max(1);
    let dt = n as f32 * DT;
    let now = tick.0;
    let touched = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(e, mut s, rates, dangers, vis)| {
        if !in_slice(e.index_u32(), n, now) {
            return;
        }
        let drop_amt = match (dangers, vis) {
            (Some(d), Some(v)) => rules::danger_drop(&d.0, &v.hits),
            _ => 0.0,
        };
        let target = rules::safety_target(drop_amt);
        let cur = s.get(StatKind::Safety);
        s.set(StatKind::Safety, rules::safety_next(cur, target, rates.safety_recover, dt));
        touched.fetch_add(1, Ordering::Relaxed);
    });
    m.updated += touched.into_inner();
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

pub fn comfort_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    map: Res<ComfortMap>,
    lod_state: Res<LodState>,
    mut m: ResMut<StatsMetrics>,
    mut q: Query<(Entity, &Transform2, &mut Stats), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.comfort.max(1);
    let now = tick.0;
    let ws = *ws;
    let ring = cfg.comfort_ring;
    let map: &ComfortMap = &map;
    let touched = AtomicU32::new(0);
    let reads: [AtomicU64; 4] = [(); 4].map(|_| AtomicU64::new(0));
    q.par_iter_mut().for_each(|(e, t, mut s)| {
        if !in_slice(e.index_u32(), n, now) {
            return;
        }
        let cl = rules::comfort_layer(t.layer);
        let mut r = [0u64; 4];
        let mean = rules::comfort_mean_counted(map, &lod_state, cl, rules::comfort_rect(t.pos, t.size, ring, ws), &mut r);
        for k in 0..4 {
            reads[k].fetch_add(r[k], Ordering::Relaxed);
        }
        s.set(StatKind::Comfort, rules::comfort_from_mean(mean));
        touched.fetch_add(1, Ordering::Relaxed);
    });
    for k in 0..4 {
        m.comfort_reads_per_level[k] += reads[k].load(Ordering::Relaxed);
    }
    m.updated += touched.into_inner();
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

pub fn social_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<StatsMetrics>,
    mut q: Query<(Entity, &mut Stats, &StatRates), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.social.max(1);
    let dt = n as f32 * DT;
    let now = tick.0;
    let touched = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(e, mut s, rates)| {
        if !in_slice(e.index_u32(), n, now) {
            return;
        }
        s.add(StatKind::Social, -rates.social_decay * dt);
        touched.fetch_add(1, Ordering::Relaxed);
    });
    m.updated += touched.into_inner();
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

pub fn toilet_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<StatsMetrics>,
    mut q: Query<(Entity, &mut Stats, &StatRates, &Bio), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.toilet.max(1);
    let dt = n as f32 * DT;
    let now = tick.0;
    let touched = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(e, mut s, rates, bio)| {
        if !in_slice(e.index_u32(), n, now) {
            return;
        }
        s.add(StatKind::Toilet, -rules::toilet_gain(rates, bio, dt));
        touched.fetch_add(1, Ordering::Relaxed);
    });
    m.updated += touched.into_inner();
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

pub fn communication_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<StatsMetrics>,
    mut q: Query<(Entity, &mut Stats, &StatRates, &Sex), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.communication.max(1);
    let dt = n as f32 * DT;
    let now = tick.0;
    let touched = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(e, mut s, rates, sex)| {
        if !in_slice(e.index_u32(), n, now) {
            return;
        }
        let loss = rules::lonely_loss(*sex, s.get(StatKind::Social), rates, dt);
        if loss > 0.0 {
            s.add(StatKind::Health, -loss);
        }
        touched.fetch_add(1, Ordering::Relaxed);
    });
    m.updated += touched.into_inner();
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Records one death: sets the guard, sends Died, inserts Dead. A creature dies once.
fn kill(
    st: &mut StatsState,
    e: Entity,
    pos: Vec2,
    cause: DeathCause,
    commands: &mut Commands,
    died: &mut MessageWriter<Died>,
    m: &mut StatsMetrics,
) {
    if st.dead {
        return;
    }
    st.dead = true;
    died.write(Died { entity: e, pos, cause });
    commands.entity(e).insert(Dead);
    m.died += 1;
    if cause == DeathCause::Starved {
        m.starved += 1;
    }
}

/// Plain loop: rolls the starvation chance and sends Died. Owns its generator.
pub fn nutrition_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut rng: Local<SimRng>,
    mut m: ResMut<StatsMetrics>,
    mut commands: Commands,
    mut died: MessageWriter<Died>,
    mut q: Query<(Entity, &Transform2, &Stats, &StatRates, &mut StatsState), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.nutrition.max(1);
    let now = tick.0;
    for (e, t, s, rates, mut st) in &mut q {
        if !in_slice(e.index_u32(), n, now) {
            continue;
        }
        m.updated += 1;
        let sat = s.get(StatKind::Satiety);
        if sat >= rates.starve_below {
            continue;
        }
        if rng.chance(rules::starve_chance(rates, sat, n)) {
            kill(&mut st, e, t.pos, DeathCause::Starved, &mut commands, &mut died, &mut m);
        }
    }
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Plain loop: regen on its slice, then the DNA check on its own slice, then the death check on every tick.
/// The DNA check only asks whether the DnaRef entity exists, so this file needs no knowledge of Dna.
pub fn health_system(
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<StatsMetrics>,
    mut commands: Commands,
    mut died: MessageWriter<Died>,
    alive: Query<()>,
    mut q: Query<(Entity, &Transform2, &mut Stats, &StatRates, &Bio, &mut StatsState, Option<&DnaRef>), Without<Dead>>,
) {
    let t0 = Instant::now();
    let n = cfg.health.max(1);
    let dt = n as f32 * DT;
    let now = tick.0;
    let dna_n = cfg.dna_check.max(1);
    for (e, t, mut s, rates, bio, mut st, dna) in &mut q {
        if in_slice(e.index_u32(), n, now) {
            m.updated += 1;
            let g = rules::regen_gain(&s, rates, bio, dt);
            if g > 0.0 {
                s.add(StatKind::Health, g);
            }
        }
        if let Some(d) = dna {
            if in_slice(e.index_u32(), dna_n, now) && !alive.contains(d.0) {
                if s.get(StatKind::Health) > 0.0 {
                    m.no_dna += 1;
                }
                s.set(StatKind::Health, 0.0);
            }
        }
        if s.get(StatKind::Health) <= 0.0 {
            kill(&mut st, e, t.pos, DeathCause::Health, &mut commands, &mut died, &mut m);
        }
    }
    m.ms += t0.elapsed().as_secs_f64() * 1000.0;
}
