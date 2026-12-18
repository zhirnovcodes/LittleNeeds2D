use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use ln_core::{ColorMask, LayerGroup, MAX_VISION_TARGETS};

/// Which layer groups a creature can look at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Groups {
    Lower,
    Higher,
    Both,
}

impl Groups {
    pub fn includes(self, g: LayerGroup) -> bool {
        match self {
            Groups::Lower => g == LayerGroup::Lower,
            Groups::Higher => g == LayerGroup::Higher,
            Groups::Both => true,
        }
    }
}

/// A creature's eyes. The view is a plain circle of `range` texels (VI2), its own footprint excluded (VI3).
#[derive(Component, Clone, Copy, Debug)]
pub struct NearSightedVision {
    /// P: circle radius in texels (1 texel = 0.1 m). Minnow 15, pike 40.
    pub range: u16,
    /// Which layer groups are read at all.
    pub groups: Groups,
}

/// One thing to look for: a colour bucket set and the group to look in.
#[derive(Clone, Copy, Debug)]
pub struct VisionTarget {
    /// Built once from a ColorRange (ColorRange::to_mask) or a single colour (ColorMask::of).
    pub mask: ColorMask,
    /// Which group to look in for it.
    pub group: LayerGroup,
}

/// Up to MAX_VISION_TARGETS (8). VisionResult.hits[i] answers targets[i].
#[derive(Component, Clone, Debug, Default)]
pub struct VisionTargets(pub ArrayVec<VisionTarget, MAX_VISION_TARGETS>);

/// Long-range eyes (4.2): the same targets as NearSightedVision (VisionTargets), read by the coarse pass and refined at
/// the finest level. Its result is LongVisionResult in core, never VisionResult.
#[derive(Component, Clone, Copy, Debug)]
pub struct LongRangeVision {
    /// Circle radius in cells.
    pub range: u16,
    pub groups: Groups,
    /// Level-0 candidates kept per target for the refine (capped at 8).
    pub refine_k: u8,
}
