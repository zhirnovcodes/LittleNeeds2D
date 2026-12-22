use std::sync::atomic::{AtomicU32, Ordering};

use arrayvec::ArrayVec;
use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Changed, Commands, Has, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use serde::{Deserialize, Serialize};
use bevy_platform::time::Instant;
use ln_core::{in_slice, ActionId, Decision, LongVisionResult, SimTick, TickSet, Transform2, VisionResult};
use stats::{Dead, StatKind, Stats};
use vision::{VisionSet, VisionTarget, VisionTargets};

use crate::components::{Advertisers, FailedTargets, NeedCurves, NeedsState};
use crate::score::{choose_with, Seen};
use crate::NeedsSet;

/// Cadence and thresholds. Defaults: re-score every 15 ticks (0.5 sim s), like vision.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NeedsConfig {
    /// Ticks between two re-scores of one creature. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub every: u32,
    /// Best score below this -> Wander.
    pub idle_threshold: f32,
    /// Bonus on the current action: 0.15 (score × 1.15).
    pub stickiness: f32,
    /// Safety fall since the last score that forces a re-score.
    pub safety_drop: f32,
    /// Wander is a built-in self-advertiser for every need a little: it scores wander_share × the highest urgency of
    /// the seven stats, so a needy creature that sees nothing better goes looking. 0: Wander only when nothing scores.
    pub wander_share: f32,
    /// Sim s a failed attempt is remembered (FailedTargets): 30.
    pub fail_memory_s: f32,
    /// Metres: a candidate target this close to a remembered failed one (same action and colour) counts as it: 1.
    pub fail_radius: f32,
}

impl Default for NeedsConfig {
    fn default() -> Self {
        Self { every: 15, idle_threshold: 0.05, stickiness: 0.15, safety_drop: 15.0, wander_share: 0.1, fail_memory_s: 30.0, fail_radius: 1.0 }
    }
}

/// Counts and timing for hosts and examples. Nothing in the simulation reads it. Values are this tick's.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct NeedsMetrics {
    pub scored: u32,
    pub interrupts: u32,
    pub forced: u32,
    pub wander: u32,
    /// Decisions this tick whose target came from the long-range result.
    pub long: u32,
    pub ms: f64,
}

/// Registers each advertiser's colour in its creature's VisionTargets (adds the list when missing), and gives
/// every creature with advertisers a Decision and a NeedsState. Runs on Added and Changed Advertisers.
pub fn attach_system(
    mut commands: Commands,
    mut q: Query<(Entity, &Advertisers, Option<&mut VisionTargets>, Has<Decision>, Has<NeedsState>, Has<FailedTargets>), Changed<Advertisers>>,
) {
    for (e, ads, targets, has_decision, has_state, has_failed) in &mut q {
        let mut ec = commands.entity(e);
        match targets {
            Some(mut t) => register(&mut t.0, ads, e),
            None => {
                let mut list = ArrayVec::new();
                register(&mut list, ads, e);
                ec.insert(VisionTargets(list));
            }
        }
        if !has_decision {
            ec.insert(Decision::default());
        }
        if !has_failed {
            ec.insert(FailedTargets::default());
        }
        if !has_state {
            // A new creature scores on its first tick, not when its slice comes round.
            ec.insert(NeedsState { rescore: true, ..Default::default() });
        }
    }
}

fn register(list: &mut ArrayVec<VisionTarget, { ln_core::MAX_VISION_TARGETS }>, ads: &Advertisers, e: Entity) {
    for a in ads.0.iter() {
        let Some(lf) = &a.look_for else { continue };
        let mask = lf.color.to_mask();
        if list.iter().any(|t| t.mask == mask && t.group == lf.group) {
            continue;
        }
        if list.try_push(VisionTarget { mask, group: lf.group }).is_err() {
            eprintln!("needs: creature {} has no room for another vision target; that advertiser is never seen", e.index_u32());
        }
    }
}

/// Every creature, every tick: a Safety fall of safety_drop or more since its last score, or a finished action,
/// asks for a re-score on the next tick (score_system reads it the same tick).
pub fn interrupt_system(
    cfg: Res<NeedsConfig>,
    mut m: ResMut<NeedsMetrics>,
    mut q: Query<(&Stats, &Decision, &mut NeedsState), (With<Advertisers>, Without<Dead>)>,
) {
    let drop = cfg.safety_drop;
    let interrupts = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(s, d, mut st)| {
        if st.last_safety - s.get(StatKind::Safety) >= drop {
            st.rescore = true;
            interrupts.fetch_add(1, Ordering::Relaxed);
        } else if d.finished {
            st.rescore = true;
        }
    });
    m.interrupts = interrupts.into_inner();
}

/// Re-scores the creatures whose slice is due this tick, and any that asked for it. Writes Decision and NeedsState.
pub fn score_system(
    cfg: Res<NeedsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<NeedsMetrics>,
    mut q: Query<
        (
            Entity,
            &Transform2,
            &Stats,
            &NeedCurves,
            &Advertisers,
            &VisionTargets,
            Option<&VisionResult>,
            Option<&LongVisionResult>,
            &mut Decision,
            &mut NeedsState,
            Option<&FailedTargets>,
        ),
        Without<Dead>,
    >,
) {
    let t0 = Instant::now();
    let (cfg, now) = (*cfg, tick.0);
    let every = cfg.every.max(1);
    let scored = AtomicU32::new(0);
    let forced = AtomicU32::new(0);
    let wander = AtomicU32::new(0);
    let long = AtomicU32::new(0);
    let empty = VisionResult::default();
    let no_fails = FailedTargets::default();
    q.par_iter_mut().for_each(|(e, t, s, c, ads, targets, seen, long_seen, mut dec, mut st, failed)| {
        if !st.rescore && !in_slice(e.index_u32(), every, now) {
            return;
        }
        let near = seen.unwrap_or(&empty);
        let ch = choose_with(ads, targets, Seen { near, long: long_seen }, s, c, dec.action, t.pos, &cfg, now, failed.unwrap_or(&no_fails));
        let d = ch.decision;
        if ch.forced {
            forced.fetch_add(1, Ordering::Relaxed);
        }
        if ch.long {
            long.fetch_add(1, Ordering::Relaxed);
        }
        if d.action == ActionId::WANDER {
            wander.fetch_add(1, Ordering::Relaxed);
        }
        *dec = d;
        st.last_tick = now;
        st.last_safety = s.get(StatKind::Safety);
        st.rescore = false;
        scored.fetch_add(1, Ordering::Relaxed);
    });
    m.scored = scored.into_inner();
    m.forced = forced.into_inner();
    m.wander = wander.into_inner();
    m.long = long.into_inner();
    m.ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Needs CorePlugin added before this plugin (SimTick). VisionPlugin and StatsPlugin are not required.
pub struct NeedsPlugin;

impl Plugin for NeedsPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().contains_resource::<SimTick>(), "NeedsPlugin needs CorePlugin added first (SimTick)");
        app.insert_resource(NeedsConfig::default())
            .init_resource::<NeedsMetrics>()
            .configure_sets(FixedUpdate, (NeedsSet::Attach, NeedsSet::Interrupt, NeedsSet::Score).chain().in_set(TickSet::Behaviour))
            .configure_sets(FixedUpdate, NeedsSet::Attach.after(VisionSet::Scan))
            .add_systems(FixedUpdate, attach_system.in_set(NeedsSet::Attach))
            .add_systems(FixedUpdate, interrupt_system.in_set(NeedsSet::Interrupt))
            .add_systems(FixedUpdate, score_system.in_set(NeedsSet::Score));
    }
}
