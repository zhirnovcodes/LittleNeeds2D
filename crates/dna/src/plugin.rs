//! DnaPlugin: the map, the registry and the three system groups (spray and expire, take, age and births), in
//! core's TickSet::Behaviour after actions. Config and metrics are resources; metrics are cumulative counters
//! (hosts take differences) and nothing in the simulation reads them.

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemSet};
use serde::{Deserialize, Serialize};
use ln_core::TickSet;
use maps::WorldSize;
use actions::{ActionSet, SpawnRequest};

use crate::aging::{age_creature_system, age_fetus_system};
use crate::repro::{birth_system, take_system, Born};
use crate::species::{SpeciesBorn, SpeciesRegistry};
use crate::world::{expire_system, spray_system, DnaMap};

/// Order inside TickSet::Behaviour: sprays (after actions), then takes, then ageing and births.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DnaSet {
    Spray,
    Take,
    Age,
}

/// Cadences and the ageing speed. Defaults: take each entity once in 5 ticks, expire every 30 ticks, write the
/// aged values every 15 ticks, age at 1 s per sim s.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DnaConfig {
    // Cadences: set by the sim from update_times (not part of the file).
    #[serde(skip)]
    pub take_every_ticks: u32,
    #[serde(skip)]
    pub expire_every_ticks: u32,
    #[serde(skip)]
    pub age_every_ticks: u32,
    /// Multiplies the ageing clock (fetus and creature).
    pub age_speed: f32,
}

impl Default for DnaConfig {
    fn default() -> Self {
        Self { take_every_ticks: 5, expire_every_ticks: 30, age_every_ticks: 15, age_speed: 1.0 }
    }
}

/// Cumulative counts since the start, the live sample count and the DNA systems' time in this tick.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub struct DnaMetrics {
    pub sprays: u64,
    pub samples_alive: usize,
    /// Samples claimed by a female (each one matched).
    pub takes: u64,
    pub rejected: u64,
    pub conceptions: u64,
    pub births: u64,
    pub new_species: u64,
    /// Sum of match scores over the takes: mean match = match_sum / takes.
    pub match_sum: f32,
    pub ms: f64,
}

/// Needs WorldSize (MapsPlugin) and, for the sprays, the SpawnRequest messages of ActionsPlugin.
pub struct DnaPlugin;

impl Plugin for DnaPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().contains_resource::<WorldSize>(), "DnaPlugin needs MapsPlugin (WorldSize)");
        let ws = *app.world().resource::<WorldSize>();
        app.insert_resource(DnaConfig::default())
            .insert_resource(DnaMap::new(ws))
            .init_resource::<SpeciesRegistry>()
            .init_resource::<DnaMetrics>()
            .add_message::<SpawnRequest>()
            .add_message::<Born>()
            .add_message::<SpeciesBorn>()
            .configure_sets(FixedUpdate, (DnaSet::Spray, DnaSet::Take, DnaSet::Age).chain().in_set(TickSet::Behaviour))
            .configure_sets(FixedUpdate, DnaSet::Spray.after(ActionSet::Apply))
            .add_systems(FixedUpdate, (spray_system, expire_system).chain().in_set(DnaSet::Spray))
            .add_systems(FixedUpdate, take_system.in_set(DnaSet::Take))
            .add_systems(FixedUpdate, (age_fetus_system, birth_system, age_creature_system).chain().in_set(DnaSet::Age));
    }
}
