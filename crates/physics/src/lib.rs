//! physics: bodies spread by density (no collisions). Fills DensityMap and PushOutMap per LOD level, rasterises the static
//! density on maps' RasterJobs, moves bodies toward MoveIntent, keeps them inside the world. See Documents/crates/
//! physics-pathfinding-vision-stats-v0.1.0.html for the spec.

pub mod busy;
pub mod components;
pub mod config;
pub mod density;
pub mod motion;
pub mod plugin;
pub mod push_out;
pub mod scenario;

pub use components::{Dynamic, MoveIntent, PushSmooth, RigidBody};
pub use config::PhysicsConfig;
pub use density::{density_fill_system, density_raster_system, density_sum_system, physics_ensure_system, MovingDensity};
pub use motion::{dynamics_system, move_system};
pub use plugin::{PhysicsMetrics, PhysicsPlugin, PhysicsSet};
pub use push_out::{mean_density_at, push_out_system, sample_push, sample_push_at, Coverage};
