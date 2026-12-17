//! Blob shape: a round, uneven outline inside a static's square footprint (rocks). The colour bake, physics'
//! density bake and the game's drawing all ask blob_depth, so what is drawn is what blocks and what is seen.
//! The outline is a circle whose radius dips by up to `rough` along three seeded waves (2, 3 and 5 per turn).

use std::f32::consts::TAU;

use bevy_ecs::component::Component;
use ln_core::Vec2;

use crate::cover::fmix32;
use crate::grid::{footprint_raw, TexRect};

/// A round, uneven outline. `rough` is 0 (a circle) to 255 (the radius dips to 0 in places); `seed` picks the waves.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlobShape {
    pub seed: u32,
    pub rough: u8,
}

/// Footprints this narrow (texels) are drawn whole: a blob would leave nothing.
const MIN_SIDE: i32 = 3;
/// Waves per turn of the outline.
const WAVES: [f32; 3] = [2.0, 3.0, 5.0];

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl BlobShape {
    /// Outline radius at angle `a`, as a share of the half side: 1 - rough × (0 to 1).
    pub fn radius(self, a: f32) -> f32 {
        let rough = self.rough as f32 / 255.0;
        let (mut sum, mut amp) = (0.0f32, 0.0f32);
        for (k, n) in WAVES.iter().enumerate() {
            let h = fmix32(self.seed ^ (k as u32 + 1).wrapping_mul(0x9e37_79b9));
            let w = 0.5 + 0.5 * unit(h);
            let phase = unit(fmix32(h)) * TAU;
            sum += w * (n * a + phase).sin();
            amp += w;
        }
        // sum / amp is in -1..1; the dip is 0..1.
        1.0 - rough * (0.5 + 0.5 * sum / amp)
    }

    /// Texel (x, y) against the outline in footprint `fp` (unclipped): None outside, else the distance from the
    /// centre as a share of the outline radius there (0 at the centre, 1 on the outline).
    pub fn depth(self, fp: TexRect, x: i32, y: i32) -> Option<f32> {
        let side = (fp.x1 - fp.x0).min(fp.y1 - fp.y0);
        if side < MIN_SIDE {
            return Some(0.0);
        }
        let half = side as f32 * 0.5;
        let c = Vec2::new((fp.x0 + fp.x1) as f32 * 0.5, (fp.y0 + fp.y1) as f32 * 0.5);
        let d = (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - c) / half;
        let len = d.length();
        let r = self.radius(d.y.atan2(d.x)).max(1e-3);
        (len <= r).then_some(len / r)
    }
}

/// The blob test for an entity at `pos` with `size`: None outside its outline (always Some without a shape).
pub fn blob_depth(shape: Option<BlobShape>, pos: Vec2, size: f32, x: i32, y: i32) -> Option<f32> {
    match shape {
        None => Some(0.0),
        Some(s) => s.depth(footprint_raw(pos, size), x, y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(n: i32) -> TexRect {
        TexRect { x0: 0, y0: 0, x1: n, y1: n }
    }

    #[test]
    fn centre_is_in_and_corners_are_out() {
        let s = BlobShape { seed: 7, rough: 90 };
        let fp = rect(20);
        assert_eq!(s.depth(fp, 10, 10).map(|d| d < 0.2), Some(true));
        for (x, y) in [(0, 0), (19, 0), (0, 19), (19, 19)] {
            assert_eq!(s.depth(fp, x, y), None, "corner {x},{y}");
        }
    }

    #[test]
    fn radius_stays_in_range() {
        let s = BlobShape { seed: 3, rough: 255 };
        for i in 0..360 {
            let r = s.radius(i as f32 / 360.0 * TAU);
            assert!((0.0..=1.0 + 1e-5).contains(&r), "{r}");
        }
        let round = BlobShape { seed: 3, rough: 0 };
        assert!((round.radius(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn tiny_footprints_stay_whole() {
        let s = BlobShape { seed: 1, rough: 255 };
        for x in 0..2 {
            for y in 0..2 {
                assert!(s.depth(rect(2), x, y).is_some());
            }
        }
    }
}
