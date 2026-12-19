//! stats crate: see Documents/crates/stats.html
//! The seven creature stats (0..=100) and the few systems that change them on their own: Safety and
//! Comfort from the world, Social and Toilet over time, Health regen and loss, and death. Runs in
//! core's TickSet::Post, after vision, needs and actions. Writes Stats; sends Died.

pub mod components;
pub mod messages;
pub mod plugin;
pub mod rules;
pub mod systems;

use bevy_ecs::schedule::SystemSet;

pub use components::{on_bite, Bio, DangerFlag, Dangers, Dead, DnaRef, Sex, StatKind, StatRates, StatsState, Stats};
pub use messages::{DeathCause, Died};
pub use plugin::{StatsConfig, StatsMetrics, StatsPlugin};

/// Order inside TickSet::Post: attach and metrics reset, then the Update chain, then Health.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatsSet {
    Attach,
    Update,
    Health,
}
