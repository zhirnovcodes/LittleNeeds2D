//! actions crate: action chains made of sub-actions, one system for every chain, bites through a bite
//! map. Knows nothing about needs or why an action was chosen. See README.md for the contract.

pub mod bite;
pub mod chain;
pub mod ids;
pub mod io;
pub mod plugin;
pub mod rates;
pub mod sub;
pub mod subs;

use bevy_ecs::schedule::SystemSet;

pub use bite::{Bite, BiteMap, Gathered, SpawnKind, SpawnRequest};
pub use chain::{ActionChain, Order, Running, Target, MAX_QUEUE, MAX_STEPS};
pub use io::{ActionInput, ActionOutput, FailCode, Outcome, StepState};
pub use plugin::{ActionsConfig, ActionsMetrics, ActionsPlugin, StepTime};
pub use rates::ActionRates;
pub use sub::{Gait, Goal, Sub};

/// Order inside TickSet::Behaviour, after PathSet::Follow and the maps' colour and nutrition fills.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionSet {
    Attach,
    Run,
    Stamp,
    Apply,
}
