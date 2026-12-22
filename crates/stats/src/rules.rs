//! Pure rules for the stat systems: no ECS. systems.rs calls these; the tests drive them through the App.

use ln_core::{ChancePerSec, Layer, Vec2, VisionHit};
use lod::LodState;
use maps::{collision_of, footprint_raw, CollisionLayer, ComfortMap, TexRect, WorldSize};

use crate::components::{Bio, DangerFlag, Sex, StatKind, StatRates, Stats};

/// Largest drop among the flags whose target has a hit. The weight is linear: 1 at 0 m, 0 at `atten` m.
pub fn danger_drop(flags: &[DangerFlag], hits: &[VisionHit]) -> f32 {
    let mut drop = 0.0f32;
    for f in flags {
        let Some(h) = hits.get(f.target as usize) else { continue };
        if h.nearest.is_none() || !h.dist.is_finite() {
            continue;
        }
        let w = if f.atten > 0.0 { (1.0 - h.dist / f.atten).max(0.0) } else { 0.0 };
        drop = drop.max(f.value * w);
    }
    drop
}

/// Safety target: 100 minus the largest drop.
pub fn safety_target(drop: f32) -> f32 {
    (100.0 - drop).clamp(0.0, 100.0)
}

/// A drop is at once; a rise is `recover` per second, never past the target.
pub fn safety_next(cur: f32, target: f32, recover: f32, dt: f32) -> f32 {
    if target < cur {
        target
    } else {
        (cur + recover * dt).min(target)
    }
}

/// The collision layer a creature's footprint is read from.
pub fn comfort_layer(layer: Layer) -> CollisionLayer {
    collision_of(layer.group())
}

/// The footprint expanded by `ring` texels, clipped to the world.
pub fn comfort_rect(pos: Vec2, size: f32, ring: i32, ws: WorldSize) -> TexRect {
    footprint_raw(pos, size).expand(ring).clip(ws)
}

/// Mean comfort over the rect's cells (S-D1, 5). Each cell reads its own comfort texel (level_at), clamped to -1..=1, so the rect is
/// computed per texel x the rect's cells in it (exact across a zone border). 0 for an empty rect.
pub fn comfort_mean(map: &ComfortMap, st: &LodState, cl: CollisionLayer, r: TexRect) -> f32 {
    comfort_mean_counted(map, st, cl, r, &mut [0; 4])
}

/// comfort_mean, also adding the cells read at each level to `reads` (index = level 0..=3).
pub fn comfort_mean_counted(map: &ComfortMap, st: &LodState, cl: CollisionLayer, r: TexRect, reads: &mut [u64; 4]) -> f32 {
    let (mut sum, mut n) = (0.0f32, 0.0f32);
    maps::write::for_hi_texels_upto(
        st,
        r,
        maps::COMFORT_TOP,
        |_| 1.0,
        |k, t, cells, _| {
            let v = map.layers[cl as usize].texel_ref(k, t).clamp(-1.0, 1.0);
            sum += v * cells;
            n += cells;
            reads[k.0 as usize] += cells as u64;
        },
    );
    if n == 0.0 { 0.0 } else { sum / n }
}

/// Mean in -1..=1 mapped to 0..=100: -1 -> 0, 0 -> 50, +1 -> 100.
pub fn comfort_from_mean(mean: f32) -> f32 {
    (mean + 1.0) * 50.0
}

/// Death chance for one roll of `every` ticks at this Satiety.
pub fn starve_chance(rates: &StatRates, satiety: f32, every: u32) -> ChancePerSec {
    ChancePerSec::new(rates.starve_curve.sample(satiety), every)
}

/// Health lost this step by a lonely male. Females lose nothing here.
pub fn lonely_loss(sex: Sex, social: f32, rates: &StatRates, dt: f32) -> f32 {
    if sex == Sex::Male && social < rates.lonely_below {
        rates.lonely_health_loss * dt
    } else {
        0.0
    }
}

/// Health gained this step: only while Satiety and Energy are both above 50.
pub fn regen_gain(s: &Stats, rates: &StatRates, bio: &Bio, dt: f32) -> f32 {
    if s.get(StatKind::Satiety) > 50.0 && s.get(StatKind::Energy) > 50.0 {
        rates.health_regen * bio.recovery * dt
    } else {
        0.0
    }
}

/// Toilet lost this step as the bowel fills over time (a positive amount, subtracted by the caller).
pub fn toilet_gain(rates: &StatRates, bio: &Bio, dt: f32) -> f32 {
    rates.toilet_fill * bio.metabolism * dt
}
