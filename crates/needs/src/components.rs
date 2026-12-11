use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use ln_core::{ActionId, ColorRange, Curve, LayerGroup};
use serde::{Deserialize, Serialize};
use stats::StatKind;

pub const MAX_ADVERTISERS: usize = 8;
pub const MAX_DELTAS: usize = 3;

/// What to look for: a colour range in a layer group. No vision index.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LookFor {
    pub color: ColorRange,
    pub group: LayerGroup,
}

/// One thing a creature is drawn to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Advertiser {
    /// None = self-advertised (Sleep, Toilet).
    pub look_for: Option<LookFor>,
    /// Opaque here: actions owns the table. ActionId::WANDER (0) is core's.
    pub action: ActionId,
    /// What the action does to my stats, e.g. (Satiety, +40).
    pub deltas: ArrayVec<(StatKind, f32), MAX_DELTAS>,
    /// Metres at which the distance weight reaches 0 (ignored for self).
    pub atten: f32,
    /// Texels seen for colour weight 1 (ignored for self); e.g. 12.
    pub full_count: u16,
    /// Urgency 0..=1 of the first delta's stat at which this action is forced.
    pub force_at: Option<f32>,
}

/// A creature's advertisers, in index order (the index is the tie-break).
#[derive(Component, Clone, Debug, Default)]
pub struct Advertisers(pub ArrayVec<Advertiser, MAX_ADVERTISERS>);

/// Stat value 0..=100 -> urgency 0..=1, one curve per StatKind (index order).
/// Falling stats use a falling curve (Satiety: square, 0 -> 1); Toilet uses a rising one (100 -> 1).
#[derive(Component, Clone, Debug)]
pub struct NeedCurves(pub [Curve; 7]);

/// Added by the plugin with Decision on Advertisers.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct NeedsState {
    /// SimTick of the last score.
    pub last_tick: u64,
    /// Safety at the last score.
    pub last_safety: f32,
    /// Re-score on this tick whatever the slice says.
    pub rescore: bool,
}
