//! Pure scoring and choosing: no ECS. Unit-tested in tests/n1_n8.rs (N4, N5, N7, N8 and the unit part of N2).

use bevy_math::Vec2;
use ln_core::{texel_centre, ActionId, ColorMask, Decision, Layer, LayerGroup, LongVisionResult, VisionHit, VisionResult};
use stats::{StatKind, Stats};
use vision::VisionTargets;

use crate::components::{Advertiser, Advertisers, FailedTargets, NeedCurves};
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
        Some(h) => (h.count / a.full_count.max(1) as f32).min(1.0),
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

/// Wander's score: share × the highest urgency of the seven stats, 0..=share. 0 for share <= 0.
pub fn wander_score(s: &Stats, c: &NeedCurves, share: f32) -> f32 {
    if share <= 0.0 {
        return 0.0;
    }
    let top = (0..7).map(|k| c.0[k].sample(s.0[k].clamp(0.0, 100.0))).fold(0.0f32, f32::max);
    share * top.clamp(0.0, 1.0)
}

/// W = colorW × statW × distW.
pub fn score(a: &Advertiser, hit: Option<&VisionHit>, s: &Stats, c: &NeedCurves) -> f32 {
    color_weight(a, hit) * stat_weight(a, s, c) * dist_weight(a, hit)
}

/// What a creature sees: the near result, and the long one if it has LongRangeVision.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub near: &'a VisionResult,
    pub long: Option<&'a LongVisionResult>,
}

/// The hit for a colour: the target's index in VisionTargets, looked up in the near result and the long one. The near
/// hit wins when it has a position; else the long hit when it has one; else the near hit (count 0). The flag is true
/// when the long hit was used. None: the colour is not registered, or neither result has an entry for it.
pub fn find_hit<'a>(mask: ColorMask, group: LayerGroup, targets: &VisionTargets, seen: Seen<'a>) -> Option<(&'a VisionHit, bool)> {
    let i = targets.0.iter().position(|t| t.mask == mask && t.group == group)?;
    let near = seen.near.hits.get(i);
    if let Some(n) = near.filter(|n| n.nearest.is_some()) {
        return Some((n, false));
    }
    if let Some(l) = seen.long.and_then(|l| l.hits.get(i)).filter(|l| l.nearest.is_some()) {
        return Some((l, true));
    }
    near.map(|n| (n, false))
}

/// The hit an advertiser looks at; None for self-advertised ones and for colours not registered.
fn hit_of<'a>(a: &Advertiser, targets: &VisionTargets, seen: Seen<'a>) -> Option<(&'a VisionHit, bool)> {
    let lf = a.look_for.as_ref()?;
    find_hit(lf.color.to_mask(), lf.group, targets, seen)
}

/// The chosen Decision, whether it was forced, and whether its target came from the long result.
#[derive(Clone, Copy, Debug)]
pub struct Choice {
    pub decision: Decision,
    pub forced: bool,
    pub long: bool,
}

/// The winner. The rules:
///
/// 1. Forced: an advertiser whose first-delta stat has urgency >= force_at (and, if it looks for a colour, a
///    match with a position) wins outright; the highest urgency first, then the lower index.
/// 2. Otherwise the highest score, the current action's score multiplied by 1 + stickiness; ties to the lower index.
///    Wander takes part as a self-advertiser for every need a little (wander_score); it wins ties.
/// 3. Wander when the best raw score is below idle_threshold (or nothing is eligible).
///
/// The near hit wins over the long one (N-D1); the long one is used only when the near one has no position.
pub fn choose(
    ads: &Advertisers,
    targets: &VisionTargets,
    seen: Seen,
    s: &Stats,
    c: &NeedCurves,
    current: ActionId,
    pos: Vec2,
    cfg: &NeedsConfig,
) -> Choice {
    choose_with(ads, targets, seen, s, c, current, pos, cfg, 0, &FailedTargets::default())
}

/// `choose` with the creature's failed-attempt memory: an advertiser whose (action, colour, target position) matches
/// a live entry of `failed` at tick `now` (within cfg.fail_radius) is not eligible, forced rule included.
pub fn choose_with(
    ads: &Advertisers,
    targets: &VisionTargets,
    seen: Seen,
    s: &Stats,
    c: &NeedCurves,
    current: ActionId,
    pos: Vec2,
    cfg: &NeedsConfig,
    now: u64,
    failed: &FailedTargets,
) -> Choice {
    let mut forced: Option<(usize, f32)> = None;
    let mut best: Option<(usize, f32)> = None; // (index, stickiness-adjusted score)
    let mut best_raw = 0.0f32;
    for (i, a) in ads.0.iter().enumerate() {
        let hit = hit_of(a, targets, seen).map(|(h, _)| h);
        let eligible = a.look_for.is_none() || hit.is_some_and(|h| h.nearest.is_some());
        if !eligible {
            continue;
        }
        if let (Some(lf), Some(p)) = (a.look_for.as_ref(), hit.and_then(|h| h.nearest).map(texel_centre)) {
            if failed.matches(a.action, lf.color.to_mask(), p, now, cfg.fail_radius) {
                continue;
            }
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

    let wander = wander_score(s, c, cfg.wander_share);
    let wander_adj = if current == ActionId::WANDER { wander * (1.0 + cfg.stickiness) } else { wander };
    let (chosen, is_forced) = match (forced, best) {
        (Some((i, _)), _) => (Some(i), true),
        (None, Some((_, b))) if wander_adj >= b => (None, false),
        (None, Some((i, _))) if best_raw >= cfg.idle_threshold => (Some(i), false),
        _ => (None, false),
    };
    let Some(i) = chosen else {
        return Choice {
            decision: Decision {
                action: ActionId::WANDER,
                target: pos,
                target_layer: Layer::Ground,
                target_mask: ColorMask::EMPTY,
                score: wander.max(best_raw).clamp(0.0, 1.0),
                finished: false,
                forced: false,
            },
            forced: false,
            long: false,
        };
    };
    let a = &ads.0[i];
    let found = hit_of(a, targets, seen);
    let hit = found.map(|(h, _)| h);
    let long = found.is_some_and(|(h, l)| l && h.nearest.is_some());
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
    Choice { decision, forced: is_forced, long }
}

/// The Decision for a re-score. See `choose` for the rules.
pub fn decide(
    ads: &Advertisers,
    targets: &VisionTargets,
    seen: Seen,
    s: &Stats,
    c: &NeedCurves,
    current: ActionId,
    pos: Vec2,
    cfg: &NeedsConfig,
) -> Decision {
    choose(ads, targets, seen, s, c, current, pos, cfg).decision
}
