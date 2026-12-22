//! needs crate: see Documents/crates/needs.html
//! Picks each creature's one current action from what is in view: advertisers scored by colour × stat × distance.
//! Runs in core's TickSet::Behaviour, after vision's scan. Writes Decision and NeedsState; never moves a body.

pub mod components;
pub mod plugin;
pub mod score;

use bevy_ecs::schedule::SystemSet;

pub use components::{Advertiser, Advertisers, FailedTarget, FailedTargets, LookFor, NeedCurves, NeedsState, MAX_ADVERTISERS, MAX_DELTAS, MAX_FAILED};
pub use plugin::{attach_system, interrupt_system, score_system, NeedsConfig, NeedsMetrics, NeedsPlugin};
pub use score::{choose, choose_with, color_weight, decide, dist_weight, find_hit, score, stat_weight, urgency, wander_score, Choice, Seen};

/// Order inside TickSet::Behaviour: attach, then the Safety interrupt, then score.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NeedsSet {
    Attach,
    Interrupt,
    Score,
}
