use bevy_ecs::resource::Resource;
use serde::{Deserialize, Serialize};

/// Tuning for the push-out field and motion. Hosts may change any field at any time.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhysicsConfig {
    /// m/s per unit of density gradient (density per texel, per texel).
    pub push: f32,
    /// Cap on the push shift, m/s.
    pub max_push: f32,
    /// How fast velocity reaches the wanted velocity, 1/s, before inertia.
    pub move_gain: f32,
    /// Slow down inside this distance of the target, m.
    pub arrive: f32,
    /// Stacked bodies: m/s per unit of overlapping density (see 4.3).
    pub jitter: f32,
    /// Density of everything outside the world, the pond bank.
    pub bank_density: f32,
    /// Stabiliser: the share of the new push a body takes each tick (0..1, 1 = off). The rest is the
    /// smoothed push from earlier ticks, so a push that flips every tick averages out instead of shaking.
    pub stabilise: f32,
    /// Stabiliser dead zone, m/s: a smoothed push weaker than this counts as 0, so balanced bodies rest.
    pub settle: f32,
    /// Density profile: a body deposits a pyramid, full density at its centre falling linearly to this
    /// share at its edge (0..1; 1 = flat square). The slope gives a push everywhere inside a body or
    /// rock, pointing to its nearest edge, and the step at the edge keeps rocks firm.
    pub edge_share: f32,
    /// Facing (P-D3): below this speed, m/s, the body keeps its facing.
    pub min_turn_speed: f32,
    /// Facing: the most a body turns per second, rad/s. 0 = no limit (the facing snaps to the velocity).
    pub max_turn_rad_s: f32,
}

impl Default for PhysicsConfig {
    fn default() -> Self {
        Self {
            push: 0.1,
            max_push: 3.0,
            move_gain: 8.0,
            arrive: 0.5,
            jitter: 0.15,
            bank_density: 100.0,
            stabilise: 0.25,
            settle: 0.02,
            edge_share: 0.5,
            min_turn_speed: 0.05,
            max_turn_rad_s: 0.0,
        }
    }
}
