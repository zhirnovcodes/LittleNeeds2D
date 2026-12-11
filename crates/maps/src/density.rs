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

/// Which collision layers a body fills: a bit mask, like a C# [Flags] enum.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CollisionMask(pub u8);

impl CollisionMask {
    pub const NONE: Self = Self(0);
    pub const GROUND: Self = Self(1 << 0);
    pub const CROWD: Self = Self(1 << 1);
    pub const BOTH: Self = Self(0b11);

    /// The single-layer mask.
    pub const fn of(l: CollisionLayer) -> Self {
        Self(1 << (l as u8))
    }

    pub const fn contains(self, l: CollisionLayer) -> bool {
        self.0 & (1 << (l as u8)) != 0
    }

    /// The layers in the mask, Ground first.
    pub fn layers(self) -> impl Iterator<Item = CollisionLayer> {
        [CollisionLayer::Ground, CollisionLayer::Crowd].into_iter().filter(move |&l| self.contains(l))
    }
}

impl std::ops::BitOr for CollisionMask {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}

impl std::ops::BitOrAssign for CollisionMask {
    fn bitor_assign(&mut self, o: Self) {
        self.0 |= o.0;
    }
}
