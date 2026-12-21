//! Definitions only. Physics writes these maps (its own passes, at level 3 for now); maps never fills them.

use bevy_ecs::resource::Resource;
use ln_core::{LayerGroup, TexRect};
use lod::{LodState, LodTex};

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

/// Summed density per collision layer, on every level.
#[derive(Resource)]
pub struct DensityMap {
    pub layers: [LodTex<f32>; 2],
    /// Raised by the writer each time it redoes part of the map. 0: the writer does not report its changes, so a
    /// reader has to look at all of it.
    pub version: u64,
    /// The cells (whole chunks, every level) the writer redid at `version`.
    pub changed: Vec<TexRect>,
}

impl DensityMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
            version: 0,
            changed: Vec::new(),
        }
    }
}

/// Push-out per collision layer: [dx, dy, magnitude], on every level.
#[derive(Resource)]
pub struct PushOutMap {
    pub layers: [LodTex<[f32; 3]>; 2],
}

impl PushOutMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new(st, [0.0; 3]), LodTex::new(st, [0.0; 3])],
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
