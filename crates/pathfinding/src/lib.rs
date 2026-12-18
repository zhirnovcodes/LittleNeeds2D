//! pathfinding crate: see Documents/crates/pathfinding.html and physics-pathfinding-vision-stats-v0.1.0.html (section 3).
//! A* on a nav grid per LOD level and collision layer. Each body routes on the level its size picks (F-D1). Produces
//! paths only; it never moves a body. Runs in core's TickSet::Behaviour.

pub mod astar;
pub mod grid;
pub mod plugin;
pub mod request;

use bevy_ecs::schedule::SystemSet;

pub use astar::{solve, Scratch, Solution};
pub use grid::{build_nav_system, line_clear, node_centre, node_of, NavGrid, NavLevel};
pub use plugin::{NavConfig, PathMetrics, PathfindingPlugin};
pub use request::{follow_system, queue_system, size_level, solve_system, Path, PathQueue, PathRequest, PathStatus};

/// Texels per node side at the finest level, v0's node (4 x 4 cells). Level k nodes are cpt(k) cells per side.
pub const NODE: u32 = 4;
/// Waypoints kept per path. A longer route is re-requested when its last kept node is reached.
pub const MAX_NODES: usize = 8;

/// Order inside TickSet::Behaviour.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathSet {
    Nav,
    Queue,
    Solve,
    Follow,
}
