use bevy_ecs::component::Component;
use ln_core::{LayerGroup, Vec2};
use maps::{collision_of, CollisionMask};

/// Takes part in physics. Density is added to every texel of the footprint, per texel, on every layer in `layers`.
#[derive(Component, Clone, Copy, Debug)]
pub struct RigidBody {
    /// e.g. minnow 1, pike 3, small rock 50, high rock 50.
    pub density: f32,
    /// Layers this body fills. A small rock is GROUND, a high rock BOTH.
    pub layers: CollisionMask,
}

impl RigidBody {
    /// Fills its own group's layer only: the usual case (Lower to Ground, Higher to Crowd).
    pub fn on(density: f32, group: LayerGroup) -> Self {
        Self { density, layers: CollisionMask::of(collision_of(group)) }
    }

    /// Blocks both layers, e.g. a high rock.
    pub fn both(density: f32) -> Self {
        Self { density, layers: CollisionMask::BOTH }
    }
}

/// The stabiliser's smoothed push shift, m/s. Added automatically with Dynamic (a required component).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct PushSmooth(pub Vec2);

/// A body that moves. Statics (MapStatic) have no Dynamic and are never moved.
#[derive(Component, Clone, Copy, Debug)]
#[require(PushSmooth)]
pub struct Dynamic {
    /// Mass-like, > 0: divides push-out and movement force.
    pub inertia: f32,
    /// m/s.
    pub velocity: Vec2,
    /// 1/s: velocity decays by exp(-friction * dt) each tick.
    pub friction: f32,
}

/// Where the body wants to go. Removed by nobody here: the caller (actions, host) owns it.
#[derive(Component, Clone, Copy, Debug)]
pub struct MoveIntent {
    /// Metres.
    pub target: Vec2,
    /// m/s.
    pub speed: f32,
}
