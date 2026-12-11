use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_math::{IVec2, Vec2};
use serde::{Deserialize, Serialize};

use crate::color::ColorMask;
use crate::layer::Layer;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct ActionId(pub u16);

impl ActionId {
    /// 0 is reserved for Wander.
    pub const WANDER: ActionId = ActionId(0);
}

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Decision {
    /// WANDER when nothing scored above the idle threshold.
    pub action: ActionId,
    /// Metres.
    pub target: Vec2,
    pub target_layer: Layer,
    pub target_mask: ColorMask,
    /// 0..=1.
    pub score: f32,
    /// Set by actions when the current action succeeds or fails; needs clears it when it writes a new decision.
    pub finished: bool,
    /// Set by needs: the winner was forced (its urgency reached force_at).
    pub forced: bool,
}

impl Default for Decision {
    fn default() -> Self {
        Self {
            action: ActionId::WANDER,
            target: Vec2::ZERO,
            target_layer: Layer::Ground,
            target_mask: ColorMask::EMPTY,
            score: 0.0,
            finished: false,
            forced: false,
        }
    }
}

pub const MAX_VISION_TARGETS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisionHit {
    /// Matching texels in view.
    pub count: u32,
    /// Texel of the nearest match.
    pub nearest: Option<IVec2>,
    /// Metres to that texel's centre; f32::INFINITY when nearest is None.
    pub dist: f32,
}

#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct VisionResult {
    /// hits[i] answers the vision crate's target i.
    pub hits: ArrayVec<VisionHit, MAX_VISION_TARGETS>,
    /// Texels examined in the last scan.
    pub scanned: u32,
    /// SimTick of the last scan.
    pub tick: u64,
}
