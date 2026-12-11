//! need_based_ai crate: joins needs and actions. On every fresh Decision it leaves the chain alone, or
//! forces the new action when its priority beats the running one by a margin, or drops it. Also cancels
//! an action it ordered that runs longer than action_timeout. See README.md and Documents/crates/need_based_ai.html.

pub mod components;
pub mod plugin;
pub mod rules;

use bevy_ecs::schedule::SystemSet;

pub use components::{NeedAiParams, NeedAiState};
pub use plugin::{attach_system, bridge_system, NeedAiConfig, NeedAiMetrics, NeedBasedAiPlugin};
pub use rules::{bridge, order_of, Verdict};

/// Order inside TickSet::Behaviour: after needs' Score, before actions' Attach, Run, Stamp and Apply.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NeedAiSet {
    Attach,
    Bridge,
}
