use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use serde::{Deserialize, Serialize};
use ln_core::TickSet;
use maps::ComfortMap;

use crate::messages::Died;
use crate::systems::{
    attach_system, begin_tick, communication_system, comfort_system, health_system, nutrition_system,
    safety_system, social_system, toilet_system,
};
use crate::StatsSet;

/// Cadence in ticks between two updates of one creature. Defaults: 15 for Safety, Comfort, Social,
/// Toilet and Health regen; 30 for Nutrition and Communication. The death check runs every tick;
/// the DNA check runs every dna_check ticks (default 300).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatsConfig {
    // Cadences: set by the sim from update_times (not part of the file).
    #[serde(skip)]
    pub safety: u32,
    #[serde(skip)]
    pub comfort: u32,
    #[serde(skip)]
    pub social: u32,
    #[serde(skip)]
    pub toilet: u32,
    #[serde(skip)]
    pub nutrition: u32,
    #[serde(skip)]
    pub communication: u32,
    #[serde(skip)]
    pub health: u32,
    /// Ticks between two DNA checks of one creature. Set by the sim from update_times (not part of the file).
    #[serde(skip)]
    pub dna_check: u32,
    /// Texels around the footprint that Comfort reads.
    pub comfort_ring: i32,
}

impl Default for StatsConfig {
    fn default() -> Self {
        Self {
            safety: 15,
            comfort: 15,
            social: 15,
            toilet: 15,
            nutrition: 30,
            communication: 30,
            health: 15,
            dna_check: 300,
            comfort_ring: 1,
        }
    }
}

/// Counts and timing for hosts and examples. Nothing in the simulation reads it. Values are this tick's.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct StatsMetrics {
    /// Creature updates this tick, summed over the systems.
    pub updated: u32,
    pub died: u32,
    pub starved: u32,
    /// Creatures whose Health the DNA check set to 0 this tick (their DnaRef names no living entity).
    pub no_dna: u32,
    /// Wall time of the stat systems this tick.
    pub ms: f64,
    /// Cells read by the comfort system this tick, per level of the cell read (index = level 0..=3).
    pub comfort_reads_per_level: [u64; 4],
}

/// Needs CorePlugin and MapsPlugin added before this plugin (ComfortMap and WorldSize come from maps).
pub struct StatsPlugin;

impl Plugin for StatsPlugin {
    fn build(&self, app: &mut App) {
        assert!(
            app.world().contains_resource::<ComfortMap>(),
            "StatsPlugin needs MapsPlugin added first (ComfortMap)"
        );
        app.insert_resource(StatsConfig::default())
            .init_resource::<StatsMetrics>()
            .add_message::<Died>()
            .configure_sets(FixedUpdate, (StatsSet::Attach, StatsSet::Update, StatsSet::Health).chain().in_set(TickSet::Post))
            .add_systems(FixedUpdate, (attach_system, begin_tick).in_set(StatsSet::Attach))
            .add_systems(
                FixedUpdate,
                (
                    safety_system,
                    comfort_system,
                    social_system,
                    toilet_system,
                    communication_system,
                    nutrition_system,
                )
                    .chain()
                    .in_set(StatsSet::Update),
            )
            .add_systems(FixedUpdate, health_system.in_set(StatsSet::Health));
    }
}
