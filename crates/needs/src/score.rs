//! Pure scoring and choosing: no ECS. Unit-tested in tests/n1_n8.rs (N4, N5, N7, N8 and the unit part of N2).

use bevy_math::Vec2;
use ln_core::{texel_centre, ActionId, ColorMask, Decision, Layer, LayerGroup, VisionHit, VisionResult};
use stats::{StatKind, Stats};
use vision::VisionTargets;

use crate::components::{Advertiser, Advertisers, NeedCurves};
use crate::plugin::NeedsConfig;

/// Stat value 0..=100 -> urgency 0..=1 through the stat's curve.
pub fn urgency(c: &NeedCurves, k: StatKind, v: f32) -> f32 {
    c.0[k.index()].sample(v.clamp(0.0, 100.0))
}

/// Relief: how much the deltas lower the urgency of their stats. Costs (a negative relief) subtract; the sum is clamped at 0.
pub fn stat_weight(a: &Advertiser, s: &Stats, c: &NeedCurves) -> f32 {
    let mut sum = 0.0;
    for &(k, d) in a.deltas.iter() {
        let v = s.get(k);
        let after = (v + d).clamp(0.0, 100.0);
        sum += urgency(c, k, v) - urgency(c, k, after);
    }
    sum.max(0.0)
}

/// min(1, count / full_count). Self-advertised: 1.
pub fn color_weight(a: &Advertiser, hit: Option<&VisionHit>) -> f32 {
    if a.look_for.is_none() {
        return 1.0;
    }
    match hit {
        Some(h) => (h.count as f32 / a.full_count.max(1) as f32).min(1.0),
        None => 0.0,
    }
}

/// max(0, 1 - dist / atten). Self-advertised: 1. Not seen (or no match): 0.
pub fn dist_weight(a: &Advertiser, hit: Option<&VisionHit>) -> f32 {
    if a.look_for.is_none() {
        return 1.0;
    }
    match hit {
        Some(h) if h.nearest.is_some() && h.dist.is_finite() && a.atten > 0.0 => (1.0 - h.dist / a.atten).max(0.0),
        _ => 0.0,
    }
}

/// W = colorW × statW × distW.
pub fn score(a: &Advertiser, hit: Option<&VisionHit>, s: &Stats, c: &NeedCurves) -> f32 {
    color_weight(a, hit) * stat_weight(a, s, c) * dist_weight(a, hit)
}

/// The hit for a colour: the VisionResult entry whose VisionTarget has this mask and group, or None.
pub fn find_hit<'a>(mask: ColorMask, group: LayerGroup, targets: &VisionTargets, seen: &'a VisionResult) -> Option<&'a VisionHit> {
    let i = targets.0.iter().position(|t| t.mask == mask && t.group == group)?;
    seen.hits.get(i)
}

/// The hit an advertiser looks at; None for self-advertised ones and for colours not registered.
fn hit_of<'a>(a: &Advertiser, targets: &VisionTargets, seen: &'a VisionResult) -> Option<&'a VisionHit> {
    let lf = a.look_for.as_ref()?;
    find_hit(lf.color.to_mask(), lf.group, targets, seen)
}

/// The winner and whether it was forced. Returns the Decision and the forced flag.
///
/// 1. Forced: an advertiser whose first-delta stat has urgency >= force_at (and, if it looks for a colour, a
///    match with a position) wins outright; the highest urgency first, then the lower index.
/// 2. Otherwise the highest score, the current action's score multiplied by 1 + stickiness; ties to the lower index.
/// 3. Wander when the best raw score is below idle_threshold (or nothing is eligible).
pub fn choose(
    ads: &Advertisers,
    targets: &VisionTargets,
    seen: &VisionResult,
    s: &Stats,
    c: &NeedCurves,
    current: ActionId,
    pos: Vec2,
    cfg: &NeedsConfig,
) -> (Decision, bool) {
    let mut forced: Option<(usize, f32)> = None;
    let mut best: Option<(usize, f32)> = None; // (index, stickiness-adjusted score)
    let mut best_raw = 0.0f32;
    for (i, a) in ads.0.iter().enumerate() {
        let hit = hit_of(a, targets, seen);
        let eligible = a.look_for.is_none() || hit.is_some_and(|h| h.nearest.is_some());
        if !eligible {
            continue;
        }
        if let (Some(f), Some(&(k, _))) = (a.force_at, a.deltas.first()) {
            let u = urgency(c, k, s.get(k));
            if u >= f && forced.is_none_or(|(_, fu)| u > fu) {
                forced = Some((i, u));
            }
        }
        let w = score(a, hit, s, c);
        best_raw = best_raw.max(w);
        let adj = if a.action == current { w * (1.0 + cfg.stickiness) } else { w };
        if best.is_none_or(|(_, b)| adj > b) {
            best = Some((i, adj));
        }
    }

    let (chosen, is_forced) = match (forced, best) {
        (Some((i, _)), _) => (Some(i), true),
        (None, Some((i, _))) if best_raw >= cfg.idle_threshold => (Some(i), false),
        _ => (None, false),
    };
    let Some(i) = chosen else {
        return (
            Decision {
                action: ActionId::WANDER,
                target: pos,
                target_layer: Layer::Ground,
                target_mask: ColorMask::EMPTY,
                score: best_raw.clamp(0.0, 1.0),
                finished: false,
                forced: false,
            },
            false,
        );
    };
    let a = &ads.0[i];
    let hit = hit_of(a, targets, seen);
    let w = score(a, hit, s, c).clamp(0.0, 1.0);
    let decision = match &a.look_for {
        None => Decision {
            action: a.action,
            target: pos,
            target_layer: Layer::Ground,
            target_mask: ColorMask::EMPTY,
            score: w,
            finished: false,
            forced: is_forced,
        },
        Some(lf) => Decision {
            action: a.action,
            target: hit.and_then(|h| h.nearest).map_or(pos, texel_centre),
            target_layer: lf.group.base(),
            target_mask: lf.color.to_mask(),
            score: w,
            finished: false,
            forced: is_forced,
        },
    };
    (decision, is_forced)
}

/// The Decision for a re-score. See `choose` for the rules.
pub fn decide(
    ads: &Advertisers,
    targets: &VisionTargets,
    seen: &VisionResult,
    s: &Stats,
    c: &NeedCurves,
    current: ActionId,
    pos: Vec2,
    cfg: &NeedsConfig,
) -> Decision {
    choose(ads, targets, seen, s, c, current, pos, cfg).0
}
