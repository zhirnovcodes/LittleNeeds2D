//! The single-zone fast path of for_hi_texels / for_hi_texels_upto gives the calls of the per-level loop.

use ln_core::{IVec2, Lod, TexRect, WorldSize};
use lod::LodState;
use maps::write::{for_hi_texels, for_hi_texels_upto};

type Call = (u8, IVec2, f32, u32);

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> TexRect {
    TexRect { x0, y0, x1, y1 }
}

fn state(shift: u8) -> LodState {
    LodState {
        world: WorldSize { w: 512, h: 512 },
        shift,
        zone_rects: [rect(128, 128, 256, 256), rect(64, 64, 320, 320), rect(0, 0, 384, 384)],
        ..LodState::default()
    }
}

/// Regions: inside each zone, across each zone edge, and the whole world.
fn regions() -> Vec<TexRect> {
    vec![
        rect(130, 130, 140, 140),
        rect(131, 133, 201, 250),
        rect(70, 70, 120, 300),
        rect(66, 66, 67, 67),
        rect(400, 400, 500, 500),
        rect(100, 150, 140, 200),
        rect(250, 250, 330, 330),
        rect(370, 10, 410, 60),
        rect(0, 0, 512, 512),
    ]
}

fn weight(c: IVec2) -> f32 {
    ((c.x * 7 + c.y * 3) % 5) as f32 * 0.25 + 0.1
}

/// The loop for_hi_texels had before the fast path.
fn old_hi(st: &LodState, region: TexRect) -> Vec<Call> {
    let mut out = Vec::new();
    for k in Lod::ALL {
        let n = k.cells_per_texel();
        let t0 = k.texel_of(IVec2::new(region.x0, region.y0));
        let t1 = k.texel_of(IVec2::new(region.x1 - 1, region.y1 - 1));
        for ty in t0.y..=t1.y {
            for tx in t0.x..=t1.x {
                let t = IVec2::new(tx, ty);
                let cells = k.texel_rect(t);
                let r = rect(cells.x0.max(region.x0), cells.y0.max(region.y0), cells.x1.min(region.x1), cells.y1.min(region.y1));
                if r.is_empty() || st.hi_at(IVec2::new(r.x0, r.y0)) != k {
                    continue;
                }
                let sum: f32 = r.cells().map(|(x, y)| weight(IVec2::new(x, y))).fold(0.0, |a, w| a + w);
                out.push((k.0, t, sum, n * n));
            }
        }
    }
    out
}

/// The loop for_hi_texels_upto had before the fast path.
fn old_upto(st: &LodState, region: TexRect, top: Lod) -> Vec<Call> {
    let mut out = Vec::new();
    for k in Lod::ALL {
        if k > top {
            break;
        }
        let n = k.cells_per_texel();
        let t0 = k.texel_of(IVec2::new(region.x0, region.y0));
        let t1 = k.texel_of(IVec2::new(region.x1 - 1, region.y1 - 1));
        for ty in t0.y..=t1.y {
            for tx in t0.x..=t1.x {
                let t = IVec2::new(tx, ty);
                let cells = k.texel_rect(t);
                let r = rect(cells.x0.max(region.x0), cells.y0.max(region.y0), cells.x1.min(region.x1), cells.y1.min(region.y1));
                if r.is_empty() {
                    continue;
                }
                let hi = st.hi_at(IVec2::new(r.x0, r.y0));
                if !(if k == top { hi >= top } else { hi == k }) {
                    continue;
                }
                let mut sum = 0.0f32;
                for (x, y) in r.cells() {
                    sum += weight(IVec2::new(x, y));
                }
                out.push((k.0, t, sum, n * n));
            }
        }
    }
    out
}

/// Same calls, same order, same sums as the per-level loop, at shifts 0 and 1.
#[test]
fn for_hi_texels_fast_path_matches_loop() {
    for shift in 0..2u8 {
        let st = state(shift);
        for region in regions() {
            let mut got = Vec::new();
            for_hi_texels(&st, region, weight, |k, t, s, n| got.push((k.0, t, s, n)));
            assert_eq!(got, old_hi(&st, region), "shift {shift} region {region:?}");
        }
    }
}

/// As above for for_hi_texels_upto, with a top below, at, and above the zones' levels.
#[test]
fn for_hi_texels_upto_fast_path_matches_loop() {
    for shift in 0..2u8 {
        let st = state(shift);
        for top in [Lod::L0, Lod::L1, Lod::L2, Lod::L3] {
            for region in regions() {
                let mut got = Vec::new();
                for_hi_texels_upto(&st, region, top, weight, |k, t, s, n| got.push((k.0, t, s, n)));
                assert_eq!(got, old_upto(&st, region, top), "shift {shift} top {} region {region:?}", top.0);
            }
        }
    }
}
