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

/// Mean of ComfortMap::read over the rect (0 for an empty rect).
pub fn comfort_mean(map: &ComfortMap, st: &LodState, cl: CollisionLayer, r: TexRect) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0u32;
    for (x, y) in r.cells() {
        sum += map.read(st, cl, ln_core::IVec2::new(x, y));
        n += 1;
    }
    if n == 0 {
        0.0
    } else {
        sum / n as f32
    }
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

/// Toilet gained this step from fill over time.
pub fn toilet_gain(rates: &StatRates, bio: &Bio, dt: f32) -> f32 {
    rates.toilet_fill * bio.metabolism * dt
}
