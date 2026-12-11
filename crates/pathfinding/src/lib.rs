//! pathfinding crate: see Documents/crates/pathfinding.html
//! A* on a coarse nav grid (4x4-texel nodes) built from maps' DensityMap. Produces paths only;
//! it never moves a body. Runs in core's TickSet::Behaviour.

pub mod astar;
pub mod grid;
pub mod plugin;
pub mod request;

use bevy_ecs::schedule::SystemSet;

pub use astar::{solve, Scratch, Solution};
pub use grid::{build_nav_system, line_clear, node_centre, node_of, NavGrid, NavLayer};
pub use plugin::{NavConfig, PathMetrics, PathfindingPlugin};
pub use request::{follow_system, queue_system, solve_system, Path, PathQueue, PathRequest, PathStatus};

/// Texels per node side: 256 x 160 texels -> 64 x 40 nodes.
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
