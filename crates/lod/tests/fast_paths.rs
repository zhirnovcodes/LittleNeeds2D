//! Pure checks of the exact shortcuts: the cheap texture modulo and the single-hi-level rect query.

use bevy_math::IVec2;
use ln_core::{Lod, TexRect, WorldSize};
use lod::tex::wrap;
use lod::LodState;

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> TexRect {
    TexRect { x0, y0, x1, y1 }
}

/// A state with hand-set nested zones: A 128..256, B 64..320, C 0..384 of a 512 world, shift 0.
fn state(shift: u8) -> LodState {
    LodState {
        world: WorldSize { w: 512, h: 512 },
        shift,
        zone_rects: [rect(128, 128, 256, 256), rect(64, 64, 320, 320), rect(0, 0, 384, 384)],
        ..LodState::default()
    }
}

/// wrap equals rem_euclid for negatives, 0, side - 1, side, 2 side, and large values, on several sides.
#[test]
fn wrap_equals_rem_euclid() {
    for side in [1, 2, 8, 64, 100, 4096] {
        let mut vals = vec![0, 1, side - 1, side, side + 1, 2 * side - 1, 2 * side, 2 * side + 1, 3 * side, 1_000_003, i32::MAX];
        for v in vals.clone() {
            vals.push(-v);
        }
        vals.extend([i32::MIN, i32::MIN + 1]);
        for v in vals {
            assert_eq!(wrap(v, side), v.rem_euclid(side), "v {v} side {side}");
        }
    }
}

/// A rect inside zone A has A's level.
#[test]
fn uniform_hi_inside_a() {
    let st = state(0);
    assert_eq!(st.uniform_hi(rect(130, 130, 200, 250)), Some(Lod::L3));
}

/// A rect inside B that does not touch A has B's level.
#[test]
fn uniform_hi_inside_b_clear_of_a() {
    let st = state(0);
    assert_eq!(st.uniform_hi(rect(70, 70, 120, 300)), Some(Lod::L2));
}

/// A rect that crosses the A/B edge has no single level.
#[test]
fn uniform_hi_straddling_a_b_is_none() {
    let st = state(0);
    assert_eq!(st.uniform_hi(rect(100, 150, 140, 200)), None);
}

/// A rect outside C is zone D.
#[test]
fn uniform_hi_in_d() {
    let st = state(0);
    assert_eq!(st.uniform_hi(rect(400, 400, 500, 500)), Some(Lod::L0));
}

/// Wherever the helper answers, it equals hi_at of every cell; at shift 1 too.
#[test]
fn uniform_hi_agrees_with_hi_at() {
    for shift in 0..2u8 {
        let st = state(shift);
        for (x0, y0, w) in [(0, 0, 40), (60, 60, 8), (120, 120, 16), (250, 250, 10), (380, 380, 30), (300, 100, 20)] {
            let r = rect(x0, y0, x0 + w, y0 + w);
            if let Some(h) = st.uniform_hi(r) {
                assert!(r.cells().all(|(x, y)| st.hi_at(IVec2::new(x, y)) == h));
            }
        }
    }
}
