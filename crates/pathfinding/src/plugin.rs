use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use serde::{Deserialize, Serialize};
use ln_core::TickSet;

use crate::grid::{build_nav_system, NavGrid};
use crate::request::{follow_system, queue_system, solve_system, PathQueue};
use crate::PathSet;

/// Tunables. Defaults from the spec.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NavConfig {
    /// A node whose densest texel is at or above this is a wall.
    pub block_density: f32,
    /// Requests solved per tick.
    pub budget: u32,
    /// A straight line is clear if no node on it costs more than this.
    pub fast_path_cost: f32,
    /// A goal moved more than this (metres) is re-requested.
    pub replan_dist: f32,
    /// Ticks to refresh the whole nav grid, one slice of rows per tick. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub nav_every: u32,
    /// Ticks between one path's blocked checks, staggered by entity. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub check_every: u32,
    /// Body size (cells) thresholds for routing: L0 at size >= [0], L1 at >= [1], L2 at >= [2], else L3 (3.1).
    pub size_cells: [f32; 3],
}

impl Default for NavConfig {
    fn default() -> Self {
        Self {
            block_density: 20.0,
            budget: 50,
            fast_path_cost: 2.0,
            replan_dist: 1.0,
            nav_every: 15,
            check_every: 10,
            size_cells: [8.0, 4.0, 2.0],
        }
    }
}

/// Timings and counts for hosts and examples. Nothing in the simulation reads it.
/// fast_paths, astar, failed and max_expanded are running totals since start (max_expanded is the
/// largest single request so far); solved_this_tick and queued describe the latest tick.
#[derive(Resource, Default, Clone)]
pub struct PathMetrics {
    pub nav_ms: f64,
    pub solve_ms: f64,
    pub queued: u32,
    pub solved_this_tick: u32,
    pub fast_paths: u32,
    pub astar: u32,
    pub failed: u32,
    pub max_expanded: u32,
    /// Solves by the level of the path's first leg (the route level, or the refined level), running total.
    pub solves_per_level: [u32; 4],
    /// Paths whose first leg was refined to a finer level, running total.
    pub refined: u32,
}

/// Needs CorePlugin and MapsPlugin, added before this plugin (the nav grid is sized from WorldSize).
pub struct PathfindingPlugin;

impl Plugin for PathfindingPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().get_resource::<lod::LodState>().is_some(), "PathfindingPlugin needs MapsPlugin added first (LodState)");
        app.insert_resource(NavConfig::default())
            .insert_resource(NavGrid::new())
            .init_resource::<PathQueue>()
            .init_resource::<PathMetrics>()
            .configure_sets(
                FixedUpdate,
                (PathSet::Nav, PathSet::Queue, PathSet::Solve, PathSet::Follow)
                    .chain()
                    .in_set(TickSet::Behaviour),
            )
            .add_systems(
                FixedUpdate,
                (
                    build_nav_system.in_set(PathSet::Nav),
                    queue_system.in_set(PathSet::Queue),
                    solve_system.in_set(PathSet::Solve),
                    follow_system.in_set(PathSet::Follow),
                ),
            );
    }
}
