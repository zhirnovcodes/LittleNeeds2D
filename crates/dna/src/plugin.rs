//! DnaPlugin: the map, the registry and the three system groups (spray and expire, take, age and births), in
//! core's TickSet::Behaviour after actions. Config and metrics are resources; metrics are cumulative counters
//! (hosts take differences) and nothing in the simulation reads them.

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::lifecycle::Add;
use bevy_ecs::observer::On;
use bevy_ecs::prelude::Commands;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemSet};
use serde::{Deserialize, Serialize};
use ln_core::TickSet;
use lod::{ChunksExposed, LodState};
use maps::{ComfortSource, WorldSize};
use stats::Dead;
use actions::{ActionSet, SpawnRequest};

use crate::aging::{age_creature_system, age_fetus_system};
use crate::repro::{birth_system, take_system, Born, DnaMissing};
use crate::species::{SpeciesBorn, SpeciesRegistry};
use crate::world::{expire_system, map_ensure_system, spray_system, DnaMap};

/// Order inside TickSet::Behaviour: the map and sprays (after actions), then takes, then ageing and births.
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
    /// Samples claimed by a female whose DNA resolved (each one matched).
    pub takes: u64,
    pub rejected: u64,
    pub conceptions: u64,
    pub births: u64,
    pub new_species: u64,
    /// Sum of match scores over the takes: mean match = match_sum / takes.
    pub match_sum: f32,
    /// Sprays by a parent with no DNA.
    pub failed_sprays: u64,
    /// Sprays by a male that is not mature yet: no sample (see spray_system).
    pub immature_sprays: u64,
    /// Takes that failed on DNA: the female's, or the claimed sample's father.
    pub failed_takes: u64,
    /// Female-tries where no candidate passed its roll. The samples stay.
    pub missed_takes: u64,
    /// Births that failed on DNA: the mother's, or the fetus's.
    pub failed_births: u64,
    /// Samples in the overflow lists now (all layers and levels).
    pub overflow: usize,
    /// Sample entries lost because the overflow list was full (cumulative).
    pub dropped: u32,
    /// Bytes per level (index = level 0..=3), all layers.
    pub bytes_per_level: [usize; 4],
    pub ms: f64,
}

/// Needs MapsPlugin (WorldSize and LodState) and, for the sprays, the SpawnRequest messages of ActionsPlugin.
pub struct DnaPlugin;

impl Plugin for DnaPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().contains_resource::<WorldSize>(), "DnaPlugin needs MapsPlugin (WorldSize)");
        assert!(app.world().contains_resource::<LodState>(), "DnaPlugin needs MapsPlugin (LodState)");
        // The map starts empty; map_ensure_system sizes it from the LOD state on its first run.
        app.insert_resource(DnaConfig::default())
            .insert_resource(DnaMap::new(&LodState::default()))
            .init_resource::<SpeciesRegistry>()
            .init_resource::<DnaMetrics>()
            .add_observer(on_creature_dead)
            .add_message::<SpawnRequest>()
            .add_message::<Born>()
            .add_message::<DnaMissing>()
            .add_message::<SpeciesBorn>()
            .add_message::<ChunksExposed>()
            .configure_sets(FixedUpdate, (DnaSet::Spray, DnaSet::Take, DnaSet::Age).chain().in_set(TickSet::Behaviour))
            .configure_sets(FixedUpdate, DnaSet::Spray.after(ActionSet::Apply))
            .add_systems(FixedUpdate, (map_ensure_system, spray_system, expire_system).chain().in_set(DnaSet::Spray))
            .add_systems(FixedUpdate, take_system.in_set(DnaSet::Take))
            .add_systems(FixedUpdate, (age_fetus_system, birth_system, age_creature_system).chain().in_set(DnaSet::Age));
    }
}

/// Observer: a creature that dies gives up its comfort, so its corpse adds nothing to the map (a poop keeps its own
/// source).
pub fn on_creature_dead(on: On<Add<Dead>>, mut commands: Commands) {
    commands.entity(on.entity).try_remove::<ComfortSource>();
}
