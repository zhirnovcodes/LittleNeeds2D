use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemSet};
use ln_core::TickSet;
use lod::LodState;
use maps::MapsSet;

use crate::busy::{busy_system, BusyChunks};
use crate::config::PhysicsConfig;
use crate::density::{density_fill_system, density_raster_system, density_sum_system, physics_ensure_system, MovingDensity};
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
    /// Moving-body density fill, downsample and sum (per tick).
    pub density_ms: f64,
    pub push_ms: f64,
    /// Move plus dynamics.
    pub motion_ms: f64,
    /// Moving bodies.
    pub bodies: u32,
    /// Moving bodies whose footprint was too big for the tile bins (painted serially).
    pub oversize: u32,
    /// Moving bodies by the level they work at (resolve(3) of their centre), levels 0..=3.
    pub bodies_per_level: [u32; 4],
    /// Static raster jobs (64 x 64 cell chunks) redone this tick.
    pub raster_jobs: u32,
    /// Chunks whose density and push were redone this tick.
    pub busy_chunks: u32,
    /// Bytes of the moving density, per level (both layers).
    pub bytes_moving: [usize; 4],
    pub max_density: f32,
    pub max_speed: f32,
    /// Non-finite values replaced by their last good value, since the plugin started.
    /// The host logs the first one.
    pub nan_fixes: u64,
}

/// Needs CorePlugin and MapsPlugin first (DensityMap, PushOutMap, StaticBase and RasterJobs come from maps).
#[derive(Default)]
pub struct PhysicsPlugin {
    pub config: PhysicsConfig,
}

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.config)
            .insert_resource(MovingDensity::new(&LodState::default()))
            .init_resource::<PhysicsMetrics>()
            .init_resource::<BusyChunks>()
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
                    physics_ensure_system.in_set(PhysicsSet::Bake),
                    density_raster_system.in_set(PhysicsSet::Bake).after(physics_ensure_system),
                    busy_system.in_set(PhysicsSet::Density).before(density_fill_system),
                    density_fill_system.in_set(PhysicsSet::Density),
                    density_sum_system.in_set(PhysicsSet::Density).after(density_fill_system),
                    push_out_system.in_set(PhysicsSet::PushOut),
                    move_system.in_set(PhysicsSet::Move),
                    dynamics_system.in_set(PhysicsSet::Dynamics),
                ),
            );
    }
}
