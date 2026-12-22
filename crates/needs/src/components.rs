use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_math::Vec2;
use ln_core::{ActionId, ColorMask, ColorRange, Curve, LayerGroup};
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
/// Every stat, Toilet included, uses a falling curve: 0 -> urgency 1, 100 -> 0 (Satiety: square).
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

/// Most failed attempts a creature remembers.
pub const MAX_FAILED: usize = 8;

/// One remembered failed attempt: the need's identifier is (action, mask, pos).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FailedTarget {
    pub action: ActionId,
    pub mask: ColorMask,
    pub pos: Vec2,
    /// SimTick at which the memory ends (the entry counts while now < until_tick).
    pub until_tick: u64,
}

/// A creature's recent failed attempts (up to 8). choose() skips an advertiser whose target matches a live entry.
/// Only attempts with a target are remembered: a self-advertiser (Sleep, Toilet) has no position, and forbidding it
/// for 30 s would leave the creature unable to rest, so those are never recorded.
#[derive(Component, Clone, Debug, Default)]
pub struct FailedTargets(pub ArrayVec<FailedTarget, MAX_FAILED>);

impl FailedTargets {
    /// Remember a failure until `until_tick`. Expired entries are dropped first; when still full, the entry with the
    /// earliest until_tick is replaced.
    pub fn record(&mut self, action: ActionId, mask: ColorMask, pos: Vec2, now: u64, until_tick: u64) {
        self.0.retain(|f| f.until_tick > now);
        let e = FailedTarget { action, mask, pos, until_tick };
        if self.0.is_full() {
            if let Some(i) = (0..self.0.len()).min_by_key(|&i| self.0[i].until_tick) {
                self.0[i] = e;
            }
        } else {
            self.0.push(e);
        }
    }

    /// True when a live entry has the same action and mask and lies within `radius` metres of `pos`.
    pub fn matches(&self, action: ActionId, mask: ColorMask, pos: Vec2, now: u64, radius: f32) -> bool {
        self.0.iter().any(|f| f.until_tick > now && f.action == action && f.mask == mask && f.pos.distance(pos) <= radius)
    }
}
