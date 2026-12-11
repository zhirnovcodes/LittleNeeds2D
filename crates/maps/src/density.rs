//! Definitions only. Physics writes these buffers; maps never fills them.

use bevy_ecs::resource::Resource;
use ln_core::LayerGroup;

use crate::grid::{LayerGrid, WorldSize};

/// The two collision layers. Index 0 Ground, 1 Crowd.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum CollisionLayer {
    Ground = 0,
    Crowd = 1,
}

/// Lower group collides on Ground, Higher on Crowd.
pub fn collision_of(g: LayerGroup) -> CollisionLayer {
    match g {
        LayerGroup::Lower => CollisionLayer::Ground,
        LayerGroup::Higher => CollisionLayer::Crowd,
    }
}

/// Summed density per collision layer.
#[derive(Resource)]
pub struct DensityMap {
    pub layers: [LayerGrid<f32>; 2],
}

impl DensityMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
        }
    }
}

/// Push-out per collision layer: [dx, dy, magnitude].
#[derive(Resource)]
pub struct PushOutMap {
    pub layers: [LayerGrid<[f32; 3]>; 2],
}

impl PushOutMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerGrid::new(ws, [0.0; 3]), LayerGrid::new(ws, [0.0; 3])],
        }
    }
}
