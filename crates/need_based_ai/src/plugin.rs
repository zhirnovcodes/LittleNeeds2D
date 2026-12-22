//! NeedBasedAiPlugin: the config and metrics, the attach system (a creature with a Decision and a chain
//! gets its NeedAiState), and the bridge system (one pass per creature, in parallel).

use std::sync::atomic::{AtomicU32, Ordering};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, Query, Res, ResMut, Resource, With, Without};
use bevy_ecs::schedule::IntoScheduleConfigs;
use serde::{Deserialize, Serialize};
use bevy_platform::time::Instant;
use ln_core::{Decision, SimTick, TickSet, DT};
use actions::{ActionChain, ActionSet, ActionsConfig};
use needs::{FailedTargets, NeedsConfig, NeedsSet, NeedsState};
use stats::Dead;

use crate::components::{NeedAiParams, NeedAiState};
use crate::rules::{bridge, order_of, Verdict};
use crate::NeedAiSet;

/// Tunables. Defaults: cancel margin 0.2 (a creature's NeedAiParams overrides it); an action still
/// running 10 sim s after it was ordered is cancelled.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NeedAiConfig {
    pub cancel_margin: f32,
    /// Sim s: an action ordered here and still running after this is cancelled.
    pub action_timeout: f32,
}

impl Default for NeedAiConfig {
    fn default() -> Self {
        Self { cancel_margin: 0.2, action_timeout: 10.0 }
    }
}

/// Counts for hosts and examples. Values of this tick (nothing in the simulation reads them).
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct NeedAiMetrics {
    pub started: u32,
    pub preempted: u32,
    pub forced: u32,
    pub timed_out: u32,
    pub dropped: u32,
    pub kept: u32,
    pub ms: f64,
}

/// A creature with a Decision and an ActionChain gets its NeedAiState.
pub fn attach_system(mut commands: Commands, q: Query<Entity, (With<Decision>, With<ActionChain>, Without<NeedAiState>)>) {
    for e in &q {
        commands.entity(e).insert(NeedAiState::default());
    }
}

/// Every living creature, every tick. The action timeout first: a running action that has run longer than
/// action_timeout since it was ordered is cancelled (its chain runs dry, actions sets finished, needs asks
/// again). Then, for a fresh Decision (needs scored it this tick), the bridge rules.
pub fn bridge_system(
    cfg: Res<NeedAiConfig>,
    needs_cfg: Res<NeedsConfig>,
    tick: Res<SimTick>,
    mut m: ResMut<NeedAiMetrics>,
    mut q: Query<
        (&Decision, &NeedsState, &mut ActionChain, &mut NeedAiState, Option<&NeedAiParams>, Option<&mut FailedTargets>),
        Without<Dead>,
    >,
) {
    let t0 = Instant::now();
    let (cfg, now) = (*cfg, tick.0);
    let until = now + (needs_cfg.fail_memory_s / DT).round() as u64;
    let started = AtomicU32::new(0);
    let preempted = AtomicU32::new(0);
    let forced = AtomicU32::new(0);
    let timed_out = AtomicU32::new(0);
    let dropped = AtomicU32::new(0);
    let kept = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(d, ns, mut chain, mut st, params, mut failed)| {
        // Failed attempts the chain reports (each once: draining empties the list), then the timeout below.
        if let Some(f) = failed.as_mut() {
            for (a, t) in chain.fails.drain(..) {
                f.record(a, t.mask, t.pos, now, until);
            }
        } else {
            chain.fails.clear();
        }
        if chain.current.is_some() && !chain.canceling {
            let age = now.saturating_sub(st.ordered_tick) as f32 * DT;
            if age >= cfg.action_timeout {
                if let (Some(f), Some(run)) = (failed.as_mut(), chain.current.as_ref()) {
                    if let (Some(t), true) = (run.order.target, run.order.action != ln_core::ActionId::WANDER) {
                        f.record(run.order.action, t.mask, t.pos, now, until);
                    }
                }
                chain.cancel();
                timed_out.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
        if ns.last_tick != now {
            return;
        }
        let margin = params.map_or(cfg.cancel_margin, |p| p.cancel_margin);
        match bridge(d, chain.current_action(), chain.is_idle(), st.priority, margin) {
            Verdict::Start => {
                chain.push(order_of(d));
                st.priority = d.score;
                st.ordered_tick = now;
                started.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::Keep => {
                st.priority = d.score;
                kept.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::Preempt => {
                chain.force(order_of(d));
                st.priority = d.score;
                st.ordered_tick = now;
                preempted.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::Force => {
                chain.force(order_of(d));
                st.priority = d.score;
                st.ordered_tick = now;
                forced.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::Drop => {
                dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    m.started = started.into_inner();
    m.preempted = preempted.into_inner();
    m.forced = forced.into_inner();
    m.timed_out = timed_out.into_inner();
    m.dropped = dropped.into_inner();
    m.kept = kept.into_inner();
    m.ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Needs NeedsPlugin and ActionsPlugin added before this plugin (their configs are asserted).
pub struct NeedBasedAiPlugin;

impl Plugin for NeedBasedAiPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().contains_resource::<NeedsConfig>(), "NeedBasedAiPlugin needs NeedsPlugin (NeedsConfig)");
        assert!(app.world().contains_resource::<ActionsConfig>(), "NeedBasedAiPlugin needs ActionsPlugin (ActionsConfig)");
        app.insert_resource(NeedAiConfig::default())
            .init_resource::<NeedAiMetrics>()
            .configure_sets(FixedUpdate, (NeedAiSet::Attach, NeedAiSet::Bridge).chain().in_set(TickSet::Behaviour))
            .configure_sets(FixedUpdate, NeedAiSet::Attach.after(NeedsSet::Score).before(ActionSet::Attach))
            .configure_sets(FixedUpdate, NeedAiSet::Bridge.after(NeedsSet::Score).before(ActionSet::Attach))
            .add_systems(FixedUpdate, attach_system.in_set(NeedAiSet::Attach))
            .add_systems(FixedUpdate, bridge_system.in_set(NeedAiSet::Bridge));
    }
}
