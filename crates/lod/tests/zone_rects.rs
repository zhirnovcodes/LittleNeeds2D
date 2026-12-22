//! L-zone-1: zone A follows the shift. Pure builds: for every zoom in the game's range and a few camera
//! centres, the viewport rect lies inside zone_rects[0], and every cell of the viewport has the same hi_at.
//! A 512 x 512 world with the default settings (the zoom range 4..8 changes the shift on this map).

use bevy_math::{IVec2, Vec2};
use ln_core::{TexRect, WorldSize};
use lod::{LodSettings, LodState, Viewport};

/// Whether `inner` lies inside `outer`, edges included.
fn inside(inner: TexRect, outer: TexRect) -> bool {
    inner.x0 >= outer.x0 && inner.y0 >= outer.y0 && inner.x1 <= outer.x1 && inner.y1 <= outer.y1
}

/// L-zone-1: the viewport (screen px / zoom cells, centred on the camera, clipped to the world) is inside
/// zone A at every zoom of the range, and all its cells have one hi_at.
#[test]
fn l_zone_1_viewport_in_zone_a_with_one_level() {
    let s = LodSettings { enabled: true, ..LodSettings::default() };
    let world = WorldSize { w: 512, h: 512 };
    let whole = TexRect { x0: 0, y0: 0, x1: 512, y1: 512 };
    let zooms = [s.zoom_min, 4.7, 5.5, 6.3, 7.2, s.zoom_max];
    let centres = [Vec2::new(5.0, 5.0), Vec2::new(25.6, 25.6), Vec2::new(45.0, 8.0), Vec2::new(12.0, 44.0)];
    for zoom in zooms {
        for centre in centres {
            let vp = Viewport { centre, size_m: Vec2::ZERO, zoom };
            let st = LodState::build(&s, world, &vp);
            // One metre is 10 cells; the centre cell as in lod::centred_rect.
            let size = s.screen_px.as_vec2() / zoom;
            let c = centre * 10.0;
            let view = TexRect {
                x0: ((c.x - size.x / 2.0).floor() as i32).max(0),
                y0: ((c.y - size.y / 2.0).floor() as i32).max(0),
                x1: ((c.x + size.x / 2.0).ceil() as i32).min(whole.x1),
                y1: ((c.y + size.y / 2.0).ceil() as i32).min(whole.y1),
            };
            let tag = format!("zoom {zoom} centre {centre}");
            assert!(inside(view, st.zone_rects[0]), "viewport in zone A, {tag}");
            // Each level in use: its zone rect is its texture window, and has_rect says so.
            for lod in ln_core::Lod::ALL {
                if st.levels[lod.0 as usize].active {
                    assert_eq!(st.has_rect(lod), st.window_rect(lod), "has_rect is the window of level {}, {tag}", lod.0);
                }
            }
            let level = st.hi_at(IVec2::new(view.x0, view.y0));
            for y in view.y0..view.y1 {
                for x in view.x0..view.x1 {
                    assert_eq!(st.hi_at(IVec2::new(x, y)), level, "one level over the viewport, {tag}");
                }
            }
        }
    }
}
