//! physics: bodies spread by density (no collisions). Fills DensityMap and PushOutMap, bakes static density,
//! moves bodies toward MoveIntent, keeps them inside the world. See README.md for the contract.

pub mod components;
pub mod config;
pub mod density;
pub mod motion;
pub mod plugin;
pub mod push_out;
pub mod scenario;

pub use components::{Dynamic, MoveIntent, PushSmooth, RigidBody};
pub use config::PhysicsConfig;
pub use density::{density_bake_system, density_fill_system};
pub use motion::{dynamics_system, move_system};
pub use plugin::{PhysicsMetrics, PhysicsPlugin, PhysicsSet};
pub use push_out::{mean_density_at, push_out_system, sample_push, sample_push_at, Coverage};
