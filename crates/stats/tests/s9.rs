//! S9: the comfort mean over cells, each cell read at its comfort level (level_at, at most level 1; S-D1). Pure: a LOD-on LodState (512 x 512 map,
//! zoom 8, camera at cell 256, chunk 16 and a 240 x 135 screen so zone D exists), ComfortMap texels set by hand and downsampled. No frames.

use ln_core::{IVec2, Vec2, WorldSize};
use lod::{LodSettings, LodState, Reduce, Viewport};
use maps::{CollisionLayer, ComfortMap};
use stats::rules::{comfort_mean, comfort_rect};

const CAMERA: f32 = 25.65;
const WS: WorldSize = WorldSize { w: 512, h: 512 };

/// A value per texel, in -1..=1, from the texel's own coordinates and level.
fn value(k: u8, t: IVec2) -> f32 {
    ((t.x * 7 + t.y * 3 + k as i32 * 5) % 11) as f32 / 5.0 - 1.0
}

/// S9: a creature in zone B, and a rect across the A/B border: the mean over cells equals the brute-force mean of the
/// per-cell reads.
#[test]
fn s9_comfort_mean_is_over_cells_each_at_its_level_at() {
    let vp = Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 };
    let settings = LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() };
    let st = LodState::build(&settings, WS, &vp);
    let mut map = ComfortMap::new(&st);
    // Fill every cell's comfort texel (its level_at) by hand (the value depends only on the texel), then downsample the chain.
    for y in 0..512 {
        for x in 0..512 {
            let h = ComfortMap::level_at(&st, IVec2::new(x, y));
            let t = h.texel_of(IVec2::new(x, y));
            *map.layers[0].texel_mut(h, t) = value(h.0, t);
            *map.layers[1].texel_mut(h, t) = -value(h.0, t);
        }
    }
    for l in map.layers.iter_mut() {
        l.downsample(&st, Reduce::Mean);
    }

    let cases = [
        ("zone B creature", Vec2::new(20.0, 20.0), 3.0),
        ("rect across the A/B border", Vec2::new(22.4, 25.6), 6.0),
    ];
    for (name, pos, size) in cases {
        let rect = comfort_rect(pos, size, 1, WS);
        let mut sum = 0.0f64;
        let mut n = 0u32;
        for (x, y) in rect.cells() {
            sum += map.read(&st, CollisionLayer::Ground, IVec2::new(x, y)) as f64;
            n += 1;
        }
        let brute = (sum / n as f64) as f32;
        let mean = comfort_mean(&map, &st, CollisionLayer::Ground, rect);
        assert!((mean - brute).abs() <= 1e-6, "S9 {name}: mean {mean} vs brute {brute}");
    }
}
