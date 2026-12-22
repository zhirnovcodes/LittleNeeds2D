//! O1–O12: zones of cells, finest level per zone and shift plus the local-index table, fixed texture
//! sizes, camera moves, wrapped addressing, clamped reads, reductions and full-chain downsampling,
//! slots, shift from zoom, and nesting (viewport ⊆ A ⊆ B ⊆ C, each zone inside the textures of
//! all its levels) at every zoom, O12: min_shift sets the finest level, and O14: the sim speed coarsens every zone.
//! Pure calls or at most 3 app frames, fixed set-ups, exact values.

use std::time::Duration;

use bevy_app::{App, Last};
use bevy_ecs::message::MessageReader;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::ResMut;
use bevy_math::{IVec2, UVec2, Vec2};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ColorMask, CorePlugin, Lod, TexRect, WorldSize};
use lod::{
    level_used, max_level, resolve_local, shift_at, shift_of, speed_shift, window_cells, ChunksExposed, LodPlugin, LodSettings, LodSlots, LodState, LodTex, LodValue, Reduce, Viewport, Zone,
};

/// One tick per app.update(): 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;

/// Camera centre: cell (256, 256), the middle of a 512 world, on chunk 16 (the LOD settings of `small`).
const CENTRE: f32 = 25.65;

#[derive(Resource)]
struct Tex(LodTex<f32>);

#[derive(Resource)]
struct Slots(LodSlots<u32>);

#[derive(Resource, Default)]
struct Seen(Vec<ChunksExposed>);

fn collect(mut reader: MessageReader<ChunksExposed>, mut seen: ResMut<Seen>) {
    seen.0.extend(reader.read().copied());
}

fn viewport(x: f32, y: f32, zoom: f32) -> Viewport {
    Viewport {
        centre: Vec2::new(x, y),
        size_m: Vec2::new(32.0, 18.0),
        zoom,
    }
}

fn app_with(settings: LodSettings, world: WorldSize, vp: Viewport) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .insert_resource(world)
        .add_plugins(LodPlugin { settings })
        .insert_resource(vp)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)))
        .init_resource::<Seen>()
        .add_systems(Last, collect);
    app
}

fn world512() -> WorldSize {
    WorldSize { w: 512, h: 512 }
}

fn lod_on() -> LodSettings {
    LodSettings {
        screen_px: UVec2::new(240, 135),
        chunk: 16,
        ..LodSettings::default()
    }
}

/// LOD on for the 512 world: zoom 4..8 px per cell, a 240 x 135 screen, 16-cell chunks (the 1920 x 1080 screen and
/// 64-cell chunks would make every window bigger than the world). Level 3 is 64 x 64 cells, level 2 128 x 128, level 1
/// 256 x 256 and level 0 the 512 map. With the camera on cell (256, 256): A (level 3) cells 224..288 x 224..288,
/// B (level 2) 192..320 x 192..320, C (level 1) 128..384 x 128..384. Zoom 8 is shift 0.
fn small() -> LodSettings {
    lod_on()
}

/// O1: zone_of gives A/B/C/D on either side of each window edge (zones are the windows of levels 3, 2, 1).
#[test]
fn o1_zone_of_cell() {
    let st = LodState::build(&small(), world512(), &viewport(CENTRE, CENTRE, 8.0));
    assert_eq!(st.zone_rects[0], TexRect { x0: 224, y0: 224, x1: 288, y1: 288 });
    assert_eq!(st.zone_rects[1], TexRect { x0: 192, y0: 192, x1: 320, y1: 320 });
    assert_eq!(st.zone_rects[2], TexRect { x0: 128, y0: 128, x1: 384, y1: 384 });
    let z = |x: i32, y: i32| st.zone_of(IVec2::new(x, y));
    assert_eq!(z(256, 256), Zone::A);
    assert_eq!(z(224, 256), Zone::A);
    assert_eq!(z(223, 256), Zone::B);
    assert_eq!(z(287, 256), Zone::A);
    assert_eq!(z(256, 287), Zone::A);
    assert_eq!(z(256, 288), Zone::B);
    assert_eq!(z(192, 256), Zone::B);
    assert_eq!(z(191, 256), Zone::C);
    assert_eq!(z(128, 256), Zone::C);
    assert_eq!(z(127, 256), Zone::D);
    assert_eq!(z(256, 383), Zone::C);
    assert_eq!(z(256, 384), Zone::D);
}

/// O2: max_level gives the finest level of each zone and shift (every level from it down to 0 is
/// present); resolve_local maps local index 0..=3 to round(local x max / 3). LodState follows both at a cell.
#[test]
fn o2_levels_per_zone_and_shift() {
    let table: [[u8; 4]; 4] = [
        // shift 0, 1, 2, 3
        [3, 2, 1, 0], // A
        [2, 1, 0, 0], // B
        [1, 0, 0, 0], // C
        [0, 0, 0, 0], // D
    ];
    for zone in Zone::ALL {
        for shift in 0..4u8 {
            assert_eq!(max_level(zone, shift), Lod(table[zone as usize][shift as usize]), "zone {zone:?} shift {shift}");
        }
    }
    // resolve_local[max][local]
    let local: [[u8; 4]; 4] = [[0, 0, 0, 0], [0, 0, 1, 1], [0, 1, 1, 2], [0, 1, 2, 3]];
    for max in 0..4u8 {
        for l in 0..4u8 {
            assert_eq!(resolve_local(l, Lod(max)), Lod(local[max as usize][l as usize]), "max {max} local {l}");
        }
    }

    // At zoom 4 (shift 1) a zone A cell has levels 2, 1, 0; local 3 is level 2, local 2 and 1 level 1.
    let st = LodState::build(&small(), world512(), &viewport(CENTRE, CENTRE, 4.0));
    assert_eq!(st.shift, 1);
    let a = IVec2::new(256, 256);
    assert_eq!(st.hi_at(a), Lod::L2);
    assert!(st.has(Lod::L0, a) && st.has(Lod::L1, a) && st.has(Lod::L2, a) && !st.has(Lod::L3, a));
    assert_eq!([3, 2, 1, 0].map(|l| st.resolve(l, a)), [Lod::L2, Lod::L1, Lod::L1, Lod::L0]);
    assert!(!st.levels[3].active);
}

/// O10: shift is the smallest s whose window, window(3 - s), holds screen / zoom + 2 chunks per axis.
/// Thresholds for the 240 x 135 screen and 16-cell chunks: shift 0 from zoom 7.5 (window 64), shift 1 from 2.5
/// (window 128), shift 2 from 1.07 (window 256), else 3.
#[test]
fn o10_shift_from_zoom() {
    let s = small();
    let world = world512();
    for (zoom, shift) in [(7.6, 0), (7.4, 1), (3.1, 1), (2.9, 1), (2.4, 2), (1.4, 2), (1.1, 2), (1.0, 3), (0.5, 3)] {
        assert_eq!(shift_of(zoom, &s, world), shift, "zoom {zoom}");
    }
    assert_eq!(window_cells(Lod::L3, &s, world), UVec2::new(64, 64));
    assert_eq!(window_cells(Lod::L2, &s, world), UVec2::new(128, 128));
    assert_eq!(window_cells(Lod::L1, &s, world), UVec2::new(256, 256));
    assert_eq!(window_cells(Lod::L0, &s, world), UVec2::new(512, 512));
}

/// O3: after 3 frames of moves and zoom changes across steps, every texture keeps its start-up
/// size, ensure never reallocates, and the sizes equal the zones clipped to the world.
#[test]
fn o3_textures_keep_their_size() {
    let mut app = app_with(lod_on(), world512(), viewport(CENTRE, CENTRE, 4.0));
    app.update();
    let st = app.world().resource::<LodState>().clone();
    let tex = LodTex::new(&st, 0.0f32);
    let slots = LodSlots::<u32>::new(&st, [32, 16, 8, 4], 16);
    let start_tex = tex.bytes();
    let start_slots = slots.bytes();
    app.insert_resource(Tex(tex));
    app.insert_resource(Slots(slots));

    for vp in [
        viewport(CENTRE + 3.2, CENTRE, 4.0),
        viewport(CENTRE + 6.4, CENTRE, 2.5),
        viewport(CENTRE + 9.6, CENTRE, 0.5),
    ] {
        app.insert_resource(vp);
        app.update();
        let st = app.world().resource::<LodState>().clone();
        assert!(!app.world_mut().resource_mut::<Tex>().0.ensure(&st));
        assert!(!app.world_mut().resource_mut::<Slots>().0.ensure(&st));
    }
    assert_eq!(app.world().resource::<Tex>().0.bytes(), start_tex);
    assert_eq!(app.world().resource::<Slots>().0.bytes(), start_slots);

    let st = app.world().resource::<LodState>();
    let cells: Vec<UVec2> = st.levels.iter().map(|l| l.size_chunks * st.chunk).collect();
    assert_eq!(
        cells,
        // window(3) = 64 x 64 for the screen at zoom 8; window(2) and window(1) double and quadruple it; L0 is the map.
        vec![UVec2::new(512, 512), UVec2::new(256, 256), UVec2::new(128, 128), UVec2::new(64, 64)]
    );
}

/// O4: moving the centre 1.5 chunks right moves every texture origin by exactly 1 chunk and exposes
/// exactly the newly covered column, one message per level.
#[test]
fn o4_move_exposes_one_column() {
    let mut app = app_with(small(), world512(), viewport(CENTRE, CENTRE, 8.0));
    app.update();
    app.world_mut().resource_mut::<Seen>().0.clear();

    // 2.4 m = 24 cells = 1.5 chunks: the centre chunk goes from 16 to 17. Level 3 origin 14 to 15 chunks.
    app.insert_resource(viewport(CENTRE + 2.4, CENTRE, 8.0));
    app.update();

    let st = app.world().resource::<LodState>();
    assert_eq!(st.levels[1].origin_chunk.x, 9);
    assert_eq!(st.levels[2].origin_chunk.x, 13);
    assert_eq!(st.levels[3].origin_chunk.x, 15);
    assert_eq!(
        app.world().resource::<Seen>().0.as_slice(),
        &[
            ChunksExposed { lod: Lod::L1, rect: TexRect { x0: 384, y0: 128, x1: 400, y1: 384 } },
            ChunksExposed { lod: Lod::L2, rect: TexRect { x0: 320, y0: 192, x1: 336, y1: 320 } },
            ChunksExposed { lod: Lod::L3, rect: TexRect { x0: 288, y0: 224, x1: 304, y1: 288 } },
        ]
    );
}

/// O4b: a zoom change across a step changes the shift and exposes every used level whole.
#[test]
fn o4b_shift_change_exposes_whole_levels() {
    let mut app = app_with(small(), world512(), viewport(CENTRE, CENTRE, 8.0));
    app.update();
    app.world_mut().resource_mut::<Seen>().0.clear();
    app.insert_resource(viewport(CENTRE, CENTRE, 4.0));
    app.update();
    let st = app.world().resource::<LodState>().clone();
    assert_eq!(st.shift, 1);
    let seen = &app.world().resource::<Seen>().0;
    let lods: Vec<u8> = seen.iter().map(|e| e.lod.0).collect();
    assert_eq!(lods, vec![0, 1, 2]);
    for e in seen {
        assert_eq!(e.rect, st.level_rect(e.lod));
    }
}

/// O5: a value written in the newly exposed column reads back at the same cell, and its wrapped
/// slot is the slot of the column that left on the other side.
#[test]
fn o5_wrapped_addressing_after_move() {
    let mut app = app_with(small(), world512(), viewport(CENTRE, CENTRE, 8.0));
    app.update();
    let st = app.world().resource::<LodState>().clone();
    app.insert_resource(Tex(LodTex::new(&st, 0.0f32)));
    app.insert_resource(viewport(CENTRE + 2.4, CENTRE, 8.0));
    app.update();

    let st = app.world().resource::<LodState>().clone();
    let cell = IVec2::new(290, 250); // in the new level-3 column (x 288..304), zone A
    let mut tex = app.world_mut().resource_mut::<Tex>();
    let tex = &mut tex.0;
    assert_eq!(tex.write(&st, cell, |v| *v = 7.0), Lod::L3);
    assert_eq!(tex.get(&st, Lod::L3, cell), Some(7.0));
    // The column that left was cells 224..240: one window width (64 texels) to the left.
    assert_eq!(tex.idx(Lod::L3, IVec2::new(288, 250)), tex.idx(Lod::L3, IVec2::new(224, 250)));
}

/// O6: sample clamps to the cell's finest level and reports the level used; get refuses only levels
/// finer than it; get_local resolves the local index.
#[test]
fn o6_sample_clamps() {
    let st = LodState::build(&small(), world512(), &viewport(CENTRE, CENTRE, 8.0));
    let mut tex = LodTex::new(&st, 0.0f32);
    let a = IVec2::new(256, 256); // zone A: 3..0
    let c = IVec2::new(140, 256); // zone C: 1..0
    let d = IVec2::new(50, 50); // zone D: 0
    for cell in [a, c, d] {
        for lod in Lod::ALL {
            *tex.texel_mut(lod, lod.texel_of(cell)) = lod.0 as f32 + 1.0;
        }
    }
    assert_eq!(tex.sample(&st, Lod::L3, c), Some((2.0, Lod::L1)));
    assert_eq!(tex.sample(&st, Lod::L2, c), Some((2.0, Lod::L1)));
    assert_eq!(tex.sample(&st, Lod::L0, c), Some((1.0, Lod::L0)));
    assert_eq!(tex.sample(&st, Lod::L0, a), Some((1.0, Lod::L0)));
    assert_eq!(tex.sample(&st, Lod::L3, a), Some((4.0, Lod::L3)));
    assert_eq!(tex.sample(&st, Lod::L3, d), Some((1.0, Lod::L0)));
    assert_eq!(tex.get(&st, Lod::L3, c), None);
    assert_eq!(tex.get(&st, Lod::L1, a), Some(2.0));
    assert_eq!(tex.get(&st, Lod::L2, a), Some(3.0));
    assert_eq!(tex.get_local(&st, 2, c), Some((2.0, Lod::L1)));
    assert_eq!(tex.get_local(&st, 1, c), Some((1.0, Lod::L0)));
    assert_eq!(tex.get_local(&st, 3, d), Some((1.0, Lod::L0)));
    assert_eq!(tex.sample(&st, Lod::L3, IVec2::new(-1, 0)), None);
}

/// O7: the reductions give exact values; downsampling fills every level below a cell's finest one,
/// level by level, and leaves texels outside the written area untouched.
#[test]
fn o7_reductions_and_full_chain() {
    let c = [1.0f32, 2.0, 3.0, 6.0];
    assert_eq!(f32::reduce(Reduce::Max, c), 6.0);
    assert_eq!(f32::reduce(Reduce::Mean, c), 3.0);
    assert_eq!(f32::reduce(Reduce::Sum, c), 12.0);
    let masks = [0, 1, 2, 3].map(ColorMask::from_bucket);
    assert_eq!(ColorMask::reduce(Reduce::Or, masks), ColorMask(0b1111));

    let st = LodState::build(&small(), world512(), &viewport(CENTRE, CENTRE, 8.0));
    let mut tex = LodTex::new(&st, 0.0f32);
    let a = IVec2::new(256, 256);
    // A zone D cell is written only at level 0: its level-0 texel (no finer level) stays untouched.
    let d = IVec2::new(50, 50);
    *tex.texel_mut(Lod::L0, Lod::L0.texel_of(d)) = -1.0;
    for (i, v) in c.into_iter().enumerate() {
        let cell = a + IVec2::new(i as i32 % 2, i as i32 / 2);
        assert_eq!(tex.write(&st, cell, |t| *t = v), Lod::L3);
    }
    tex.downsample(&st, Reduce::Max);
    assert_eq!(tex.get(&st, Lod::L2, a), Some(6.0));
    assert_eq!(tex.get(&st, Lod::L1, a), Some(6.0));
    assert_eq!(tex.get(&st, Lod::L0, a), Some(6.0));
    assert_eq!(*tex.texel_mut(Lod::L0, Lod::L0.texel_of(d)), -1.0);
}

/// O8: each level holds slots[k] entries per texel; the next one goes to overflow and is still
/// found. With no overflow room the entry is dropped and counted.
#[test]
fn o8_slots_and_overflow() {
    let st = LodState::build(&lod_on(), world512(), &viewport(CENTRE, CENTRE, 4.0));
    let slots = [4u8, 3, 2, 1];
    let mut store = LodSlots::<u32>::new(&st, slots, 4);
    for lod in Lod::ALL {
        let k = lod.0 as usize;
        let values: Vec<u32> = (0..=slots[k] as u32).map(|i| 10 * k as u32 + i + 1).collect();
        for v in &values {
            assert!(store.push(lod, IVec2::ZERO, *v));
        }
        assert_eq!(store.overflow_len(lod), 1);
        assert_eq!(store.iter(lod, IVec2::ZERO).collect::<Vec<_>>(), values);
    }
    assert_eq!(store.dropped, 0);

    let mut full = LodSlots::<u32>::new(&st, slots, 0);
    for v in 0..=slots[0] as u32 {
        full.push(Lod::L0, IVec2::ZERO, v + 1);
    }
    assert_eq!(full.dropped, 1);
    assert_eq!(full.overflow_len(Lod::L0), 0);
}

fn inside(inner: TexRect, outer: TexRect) -> bool {
    inner.x0 >= outer.x0 && inner.y0 >= outer.y0 && inner.x1 <= outer.x1 && inner.y1 <= outer.y1
}

/// O11: for zooms across every shift and camera centres in the middle and at the edges, the viewport
/// (clipped to the world) is inside the zone of its shift, A inside B inside C, and each zone is inside the
/// textures of all its levels, max_level down to 0. Pure builds on the 512 world.
#[test]
fn o11_zones_nest_at_every_zoom() {
    let s = small();
    let world = WorldSize { w: 512, h: 512 };
    let wr = TexRect { x0: 0, y0: 0, x1: 512, y1: 512 };
    for zoom in [8.0, 7.9, 4.0, 3.9, 3.0, 2.9, 1.4, 1.3, 0.5, 0.25] {
        for centre in [Vec2::new(25.6, 25.6), Vec2::new(5.0, 5.0), Vec2::new(40.0, 30.0)] {
            let vp = viewport(centre.x, centre.y, zoom);
            let st = LodState::build(&s, world, &vp);
            let size = s.screen_px.as_vec2() / zoom;
            let c = centre * 10.0;
            let view = TexRect {
                x0: ((c.x - size.x / 2.0).floor() as i32).max(0),
                y0: ((c.y - size.y / 2.0).floor() as i32).max(0),
                x1: ((c.x + size.x / 2.0).ceil() as i32).min(512),
                y1: ((c.y + size.y / 2.0).ceil() as i32).min(512),
            };
            let [a, b, cc] = st.zone_rects;
            let tag = format!("zoom {zoom} centre {centre}");
            // Zone A is the window of level 3 - shift, and it holds the viewport.
            assert!(inside(view, st.zone_rects[0]), "viewport in zone A, {tag}");
            assert!(inside(a, b) && inside(b, cc) && inside(cc, wr), "A in B in C, {tag}");
            for (z, r) in [Zone::A, Zone::B, Zone::C].into_iter().zip(st.zone_rects) {
                for k in (0..=max_level(z, st.shift).0).map(Lod) {
                    assert!(level_used(k, st.shift) || k == Lod::L0, "level {k:?} used, {tag}");
                    assert!(inside(r, st.level_rect(k)), "zone {z:?} inside level {k:?}, {tag}");
                }
            }
        }
    }
}

/// O12: min_shift sets the finest level everywhere. On a 256 x 160 map (the window of level 3 covers all of it),
/// min_shift 0..=3 gives hi 3, 2, 1, 0 at the centre and at the four corners, and has_rect of that level is the whole map.
#[test]
fn o12_min_shift_sets_the_finest_level_everywhere() {
    let world = WorldSize { w: 256, h: 160 };
    let whole = TexRect { x0: 0, y0: 0, x1: 256, y1: 160 };
    let vp = viewport(12.8, 8.0, 8.0);
    let cells = [IVec2::new(128, 80), IVec2::new(0, 0), IVec2::new(255, 0), IVec2::new(0, 159), IVec2::new(255, 159)];
    for min_shift in 0..=3u8 {
        let s = LodSettings { min_shift, zoom_min: 8.0, zoom_max: 8.0, screen_px: UVec2::new(1024, 256), ..LodSettings::default() };
        let st = LodState::build(&s, world, &vp);
        let want = Lod(3 - min_shift);
        for cell in cells {
            assert_eq!(st.hi_at(cell), want, "min_shift {min_shift} cell {cell}");
        }
        assert_eq!(st.has_rect(want), whole, "min_shift {min_shift}");
    }
}

/// O13: a map smaller than the screen is at full detail. With the default settings (1920 x 1080), a 256 x 160 map has
/// shift 0 at both ends of the zoom range, and every corner has level 3.
#[test]
fn o13_a_map_smaller_than_the_screen_keeps_level_3() {
    let world = WorldSize { w: 256, h: 160 };
    let s = LodSettings { ..LodSettings::default() };
    for zoom in [s.zoom_min, s.zoom_max] {
        assert_eq!(shift_of(zoom, &s, world), 0, "zoom {zoom}");
        let st = LodState::build(&s, world, &viewport(128.0, 80.0, zoom));
        for cell in [IVec2::new(0, 0), IVec2::new(255, 0), IVec2::new(0, 159), IVec2::new(255, 159)] {
            assert_eq!(st.hi_at(cell), Lod::L3, "zoom {zoom} cell {cell}");
        }
    }
}

/// O14: the speed shift. On a 256 x 160 map (shift 0 at x1), x1, x2, x4 and x8 give hi 3, 2, 1, 1 at the centre and the
/// corners, and level 3 is unused from x2.
#[test]
fn o14_speed_coarsens_every_zone() {
    let world = WorldSize { w: 256, h: 160 };
    let s = LodSettings { ..LodSettings::default() };
    let vp = viewport(128.0, 80.0, s.zoom_min);
    for (speed, want) in [(1.0, 3u8), (2.0, 2), (4.0, 1), (8.0, 1)] {
        assert_eq!(shift_at(vp.zoom, speed, &s, world), speed_shift(speed));
        let st = LodState::build_at(&s, world, &vp, speed);
        for cell in [IVec2::new(128, 80), IVec2::new(0, 0), IVec2::new(255, 159)] {
            assert_eq!(st.hi_at(cell), Lod(want), "x{speed} cell {cell}");
        }
        assert_eq!(st.levels[3].active, speed < 2.0, "x{speed}");
    }
}
