//! V8–V13: long range, the presence weights and the own-presence subtraction. Each test but V10 is pure: it builds a LodState
//! directly (LOD on: the 512 x 512 map, zoom 8, camera at cell 256), fills the colour map by hand,
//! downsamples it, and calls the scan functions. Only V10 runs the app, for one tick.

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    bucket_of, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Lod, LongVisionResult, Render, Rgba8, SimTick, Transform2, Vec2,
    VisionResult, TEXELS_PER_METRE,
};
use lod::{LodSettings, LodState, Reduce, Viewport};
use maps::{ColorMap, MapsPlugin, TexRect, WorldSize};
use vision::{
    long_scan, scan, Groups, LongRangeVision, NearSightedVision, View, VisionConfig, VisionPlugin, VisionTarget, VisionTargets,
};

const RED: Rgba8 = Rgba8::rgb(230, 40, 40);
const BLUE: Rgba8 = Rgba8::rgb(40, 60, 230);
/// The camera centre (metres) of the 512 x 512 LOD map: cell 256.
const CAMERA: f32 = 25.65;
const WS: WorldSize = WorldSize { w: 512, h: 512 };

/// LOD settings for the 512 world: screen 240 x 135 px at zoom 8, chunk 16 cells (zone A 224..288, B 192..320, C 128..384).
fn lod_settings() -> LodSettings {
    LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() }
}

fn lod_state() -> LodState {
    let vp = Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 };
    LodState::build(&lod_settings(), WS, &vp)
}

fn target(c: Rgba8) -> VisionTarget {
    VisionTarget { mask: ColorMask::of(c), group: LayerGroup::Lower }
}

/// Writes `n` presence to bucket b of the Ground layer at a texel of level k (the hi texel of a cell).
fn put(map: &mut ColorMap, st: &LodState, k: Lod, t: IVec2, b: u8, n: u8) {
    let _ = st;
    map.layers[0].texel_mut(k, t).add(b, n);
}

/// V8: the long-range nearest cell and dist equal a brute-force scan of the same circle, texel by texel at the finest
/// level, for three matching spots in zones A, B and D (each in its own level-0 texel).
#[test]
fn v8_long_range_matches_brute_force_at_finest_level() {
    let st = lod_state();
    let mut map = ColorMap::new(&st);
    let bucket = bucket_of(RED);
    // Spots: A (1000, 1000) at level 3; B (1100, 1290) at level 2; D (1024, 1700) at level 0.
    let spots = [(IVec2::new(240, 240), Lod::L3), (IVec2::new(200, 260), Lod::L2), (IVec2::new(30, 40), Lod::L0)];
    for (cell, k) in spots {
        assert_eq!(st.hi_at(cell), k, "spot {cell:?} must be in its zone");
        put(&mut map, &st, k, k.texel_of(cell), bucket, 15);
    }
    map.layers[0].downsample(&st, Reduce::Mean);

    let pos = Vec2::new(25.6, 25.6);
    let v = View::new(pos, 700, TexRect::default());
    let targets = [target(RED)];
    let mut long = LongVisionResult::default();
    long_scan(&map, &st, WS, &v, Groups::Lower, &targets, 4, &mut long);

    // Brute force: every texel corner in the circle, at its finest level.
    let c = pos * TEXELS_PER_METRE;
    let (mut best, mut nearest) = (f32::INFINITY, None);
    for y in 0..512 {
        for x in 0..512 {
            let h = st.hi_at(IVec2::new(x, y));
            let n = h.cells_per_texel() as i32;
            if x % n != 0 || y % n != 0 {
                continue;
            }
            let (cx, cy) = (x as f32 + n as f32 / 2.0, y as f32 + n as f32 / 2.0);
            let d2 = (cx - c.x).powi(2) + (cy - c.y).powi(2);
            if d2 > 700.0 * 700.0 || d2 >= best {
                continue;
            }
            let p = map.layers[0].sample(&st, h, IVec2::new(x, y)).map_or(0, |(p, _)| p.in_range(ColorMask::of(RED)));
            if p > 0 {
                best = d2;
                nearest = Some(IVec2::new(x + n / 2, y + n / 2));
            }
        }
    }
    let hit = long.hits[0];
    assert_eq!(hit.nearest, nearest, "V8: nearest cell");
    assert!((hit.dist - best.sqrt() / TEXELS_PER_METRE).abs() <= 1e-6, "V8: dist {} vs brute {}", hit.dist, best.sqrt() / 10.0);
}

/// V9: a near hit read at level 1 reports its level and its texel's centre.
#[test]
fn v9_near_hit_at_level_1_reports_level_and_texel_centre() {
    let st = lod_state();
    let mut map = ColorMap::new(&st);
    // Zone C (cell 140, 300 is outside zone B): the level-1 texel (35, 75) covers cells 140..144 x 300..304.
    let t = IVec2::new(35, 75);
    assert_eq!(st.hi_at(IVec2::new(140, 300)), Lod::L1);
    put(&mut map, &st, Lod::L1, t, bucket_of(RED), 15);
    let v = View::new(Vec2::new(11.0, 30.0), 40, TexRect::default());
    let mut out = VisionResult::default();
    scan(&map, &st, WS, &v, Groups::Lower, &[target(RED)], &mut out);
    let hit = out.hits[0];
    assert_eq!(hit.lod, Lod::L1);
    assert_eq!(hit.nearest, Some(IVec2::new(t.x * 4 + 2, t.y * 4 + 2)));
    let centre = Vec2::new((t.x * 4 + 2) as f32, (t.y * 4 + 2) as f32);
    let want = centre.distance(Vec2::new(110.0, 300.0)) / TEXELS_PER_METRE;
    assert!((hit.dist - want).abs() <= 1e-6, "V9: dist {} vs {}", hit.dist, want);
}

/// V10: the two scans keep separate results. After one tick a creature with both visions has a LongVisionResult, and its
/// VisionResult equals that of a creature with near vision only at the same place.
#[test]
fn v10_long_and_near_results_are_separate() {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin::default())
        .add_plugins(VisionPlugin)
        .insert_resource(VisionConfig { every: 1, long_every: 1 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(33_333_334)));
    let at = |x: f32| Transform2 { pos: Vec2::new(x, 8.05), size: 1.0, layer: Layer::Ground, rot: 0.0 };
    // One red match inside both ranges, one only the long range reaches.
    app.world_mut().spawn((at(12.05), Render::new(RED)));
    app.world_mut().spawn((at(16.05), Render::new(RED)));
    let viewer = (
        at(10.05),
        Render::new(BLUE),
        NearSightedVision { range: 30, groups: Groups::Lower },
        VisionTargets([target(RED)].into_iter().collect()),
    );
    let near = app.world_mut().spawn(viewer.clone()).id();
    let both = app.world_mut().spawn((viewer, LongRangeVision { range: 80, groups: Groups::Lower, refine_k: 4 })).id();
    while app.world().resource::<SimTick>().0 < 1 {
        app.update();
    }
    let w = app.world();
    let a = w.get::<VisionResult>(near).unwrap();
    let b = w.get::<VisionResult>(both).unwrap();
    assert_eq!(a.hits[0].count, 1.0, "V10: near vision sees one match");
    assert_eq!(a, b, "V10: the long scan does not touch the near result");
    // The long scan reads level 0: each 1-cell red sits alone in its own level-0 texel (cells 120 and 160), so each
    // counts the smallest presence step, 1/15, times the texel's 64 cells.
    let long = w.get::<LongVisionResult>(both).unwrap().hits[0].count;
    let want = 2.0 * 64.0 / 15.0;
    assert!((long - want).abs() <= 1e-4, "V10: the long scan sees both: {long} vs {want}");
    assert!(w.get::<LongVisionResult>(near).is_none(), "V10: no long result without LongRangeVision");
}

/// V11: the count is presence-weighted, in cells: 3 minnow cells at level 3 with presence 5 give 1.0, and one level-1
/// texel with presence 4 gives 4/15 x 16.
#[test]
fn v11_count_is_presence_weighted_in_cells() {
    let st = lod_state();
    let mut map = ColorMap::new(&st);
    // Cells 240..243 x 240 are in zone A, where level 3 is the hi level.
    assert_eq!(st.hi_at(IVec2::new(240, 240)), Lod::L3, "cells must be in zone A");
    for x in 240..243 {
        put(&mut map, &st, Lod::L3, IVec2::new(x, 240), bucket_of(BLUE), 5);
    }
    let v = View::new(Vec2::new(24.0, 24.0), 20, TexRect::default());
    let mut out = VisionResult::default();
    scan(&map, &st, WS, &v, Groups::Lower, &[target(BLUE)], &mut out);
    assert!((out.hits[0].count - 1.0).abs() <= 1e-5, "V11: three cells at presence 5 count {}", out.hits[0].count);

    let st = lod_state();
    let mut map = ColorMap::new(&st);
    put(&mut map, &st, Lod::L1, IVec2::new(35, 75), bucket_of(BLUE), 4);
    let v = View::new(Vec2::new(11.0, 30.0), 40, TexRect::default());
    let mut out = VisionResult::default();
    scan(&map, &st, WS, &v, Groups::Lower, &[target(BLUE)], &mut out);
    let want = 4.0 / 15.0 * 16.0;
    assert!((out.hits[0].count - want).abs() <= 1e-5, "V11: level-1 texel count {} vs {want}", out.hits[0].count);
}

/// V12: a creature's own presence is taken out of its own bucket at a coarse level. Alone in a level-0 texel it counts 0;
/// with a second 1-cell creature of its colour in the same texel it counts 1 / 15 x 64.
#[test]
fn v12_own_presence_is_subtracted_at_a_coarse_level() {
    let st = lod_state();
    let bucket = bucket_of(BLUE);
    // The viewer: one cell at cell (100, 100), level 0 (zone D). Its texel holds its own presence ceil(15 / 64) = 1.
    let t = IVec2::new(12, 12); // level-0 texel of cells 96..104 x 96..104
    assert_eq!(st.hi_at(IVec2::new(100, 100)), Lod::L0);
    let own = TexRect { x0: 100, y0: 100, x1: 101, y1: 101 };
    let v = View::new(Vec2::new(10.0, 10.0), 30, own).with_colour(LayerGroup::Lower, bucket);

    let mut map = ColorMap::new(&st);
    put(&mut map, &st, Lod::L0, t, bucket, 1);
    let mut out = VisionResult::default();
    scan(&map, &st, WS, &v, Groups::Lower, &[target(BLUE)], &mut out);
    assert!(out.hits[0].count.abs() <= 1e-6, "V12: alone, count {}", out.hits[0].count);

    put(&mut map, &st, Lod::L0, t, bucket, 1);
    let mut out = VisionResult::default();
    scan(&map, &st, WS, &v, Groups::Lower, &[target(BLUE)], &mut out);
    let want = 1.0 / 15.0 * 64.0;
    assert!((out.hits[0].count - want).abs() <= 1e-5, "V12: with a second creature, count {} vs {want}", out.hits[0].count);
}

/// V13: the near scan gives exactly what the rules of 4.1 give texel by texel: every texel whose first cell has that level
/// as its finest and whose centre is in the circle, the own footprint skipped at level 3 and subtracted at coarser levels.
/// Circles inside zones, across zone borders and at the edge of the world.
#[test]
fn v13_near_scan_equals_the_rules_texel_by_texel() {
    let own_bucket = bucket_of(BLUE);
    let targets = [
        target(RED),
        target(BLUE),
        VisionTarget { mask: ColorMask::of(RED).union(ColorMask::of(BLUE)), group: LayerGroup::Higher },
        VisionTarget { mask: ColorMask::EMPTY, group: LayerGroup::Lower },
    ];
    let st = lod_state();
    let mut map = ColorMap::new(&st);
    for (g, l) in map.layers.iter_mut().enumerate() {
        for k in Lod::ALL {
            // Fixed, uneven presence on a third of the texels.
            for (i, p) in l.level_mut(k).iter_mut().enumerate() {
                let h = i * 7919 + g * 31 + k.0 as usize * 17;
                if h % 3 == 0 {
                    p.add([bucket_of(RED), own_bucket][h % 2], (h % 16) as u8);
                }
            }
        }
    }
    for (x, y, range) in [(256.3, 256.7, 20), (200.5, 300.2, 37), (300.0, 400.9, 60), (400.1, 60.4, 90), (3.2, 500.6, 50), (256.0, 256.0, 260)] {

        let own = TexRect { x0: x as i32 - 1, y0: y as i32 - 1, x1: x as i32 + 2, y1: y as i32 + 2 };
        let v = View::new(Vec2::new(x, y) / TEXELS_PER_METRE, range, own).with_colour(LayerGroup::Lower, own_bucket);
        let mut got = VisionResult::default();
        scan(&map, &st, WS, &v, Groups::Both, &targets, &mut got);

        let (mut count, mut best, mut scanned) = ([0f32; 4], [(f32::INFINITY, None, Lod::L3); 4], 0u32);
        for k in [Lod::L3, Lod::L2, Lod::L1, Lod::L0] {
            let n = k.cells_per_texel() as i32;
            let reach = range as i32 + n;
            for ty in (y as i32 - reach).div_euclid(n)..=(y as i32 + reach).div_euclid(n) {
                for tx in (x as i32 - reach).div_euclid(n)..=(x as i32 + reach).div_euclid(n) {
                    let c = IVec2::new(tx * n, ty * n);
                    if c.x < 0 || c.y < 0 || c.x >= WS.w as i32 || c.y >= WS.h as i32 || st.hi_at(c) != k {
                        continue;
                    }
                    let d2 = (Vec2::new(tx as f32 + 0.5, ty as f32 + 0.5) * n as f32 - v.centre).length_squared();
                    let under = (own.x1.min(c.x + n) - own.x0.max(c.x)).max(0) * (own.y1.min(c.y + n) - own.y0.max(c.y)).max(0);
                    if d2 > v.r2 || (k == Lod::L3 && under > 0) {
                        continue;
                    }
                    scanned += 1;
                    for (i, t) in targets.iter().enumerate() {
                        let lower = t.group == LayerGroup::Lower;
                        let p = map.layers[if lower { 0 } else { 1 }].get(&st, k, c).unwrap();
                        let own_presence = (under * 15 + n * n - 1) / (n * n);
                        let w: i32 = t.mask.iter().map(|b| {
                            let cut = if lower && b == own_bucket { own_presence } else { 0 };
                            (p.get(b) as i32 - cut).max(0)
                        }).sum();
                        if w > 0 {
                            count[i] += w.min(15) as f32 / 15.0 * (n * n) as f32;
                            if d2 < best[i].0 {
                                best[i] = (d2, Some(c + IVec2::splat(n / 2)), k);
                            }
                        }
                    }
                }
            }
        }
        let at = format!("V13 circle at ({x}, {y}) range {range}");
        assert_eq!(got.scanned, scanned, "{at}: texels");
        for i in 0..targets.len() {
            let h = got.hits[i];
            assert!((h.count - count[i]).abs() <= 1e-3 * count[i].max(1.0), "{at}, target {i}: count {} want {}", h.count, count[i]);
            assert_eq!((h.nearest, h.lod), (best[i].1, best[i].2), "{at}, target {i}");
        }
    }
}
