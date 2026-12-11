use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::common_conditions::resource_changed;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemCondition, SystemSet};
use ln_core::TickSet;
use maps::{base_version_changed, MapsSet};

use crate::config::PhysicsConfig;
use crate::density::{density_bake_system, density_fill_system};
use crate::motion::{dynamics_system, move_system};
use crate::push_out::push_out_system;

/// Order inside TickSet::Physics (4.5). Maps' Bake and Hash are interleaved with these.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhysicsSet {
    Bake,
    Density,
    PushOut,
    Move,
    Dynamics,
}

/// Timings and counts for hosts and the example. Nothing in the simulation reads it.
/// Times are per tick, in milliseconds; the host averages them.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct PhysicsMetrics {
    /// Static bake (when it runs) plus the per-tick density fill.
    pub density_ms: f64,
    pub push_ms: f64,
    /// Move plus dynamics.
    pub motion_ms: f64,
    /// Moving bodies.
    pub bodies: u32,
    /// Moving bodies whose footprint was too big for the tile bins (painted serially).
    pub oversize: u32,
    pub max_density: f32,
    pub max_speed: f32,
    /// Non-finite values replaced by their last good value, since the plugin started.
    /// The host logs the first one.
    pub nan_fixes: u64,
}

/// Needs CorePlugin and MapsPlugin first (DensityMap, PushOutMap and StaticBase come from maps).
#[derive(Default)]
pub struct PhysicsPlugin {
    pub config: PhysicsConfig,
}

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.config)
            .init_resource::<PhysicsMetrics>()
            .configure_sets(
                FixedUpdate,
                (
                    MapsSet::Bake,
                    PhysicsSet::Bake,
                    MapsSet::Hash,
                    PhysicsSet::Density,
                    PhysicsSet::PushOut,
                    PhysicsSet::Move,
                    PhysicsSet::Dynamics,
                )
                    .chain()
                    .in_set(TickSet::Physics),
            )
            .add_systems(
                FixedUpdate,
                (
                    // Re-bake when statics change, and when the config changes (edge_share reshapes rocks too).
                    density_bake_system
                        .in_set(PhysicsSet::Bake)
                        .run_if(base_version_changed.or_eager(resource_changed::<PhysicsConfig>)),
                    density_fill_system.in_set(PhysicsSet::Density),
                    push_out_system.in_set(PhysicsSet::PushOut),
                    move_system.in_set(PhysicsSet::Move),
                    dynamics_system.in_set(PhysicsSet::Dynamics),
                ),
            );
    }
}
