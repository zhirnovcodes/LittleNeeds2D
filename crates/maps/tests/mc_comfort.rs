//! Creature comfort on the map, levels 0 and 1 only (maturity-comfort spec, section C): MC-7 to MC-9.
//! LOD on: a 512 x 512 map, the camera at cell 256 and chunk 16, so zone A is the viewport and zones B to D follow.

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{CorePlugin, IVec2, Layer, Lod, SimTick, Transform2, Vec2};
use lod::{LodSettings, LodState, Viewport};
use maps::{CollisionLayer, ComfortMap, ComfortSource, MapsPlugin, StaticBase, StillMaps, WorldSize};

const TICK_NS: u64 = 33_333_334;
const WS: WorldSize = WorldSize { w: 512, h: 512 };
const CAMERA: f32 = 25.65;

fn settings() -> LodSettings {
    LodSettings { zoom_min: 2.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() }
}

fn state(zoom: f32) -> LodState {
    let vp = Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom };
    LodState::build(&settings(), WS, &vp)
}

/// MC-7: level_at(cell) = min(hi_at(cell), L1) for a cell of every zone, at shift 0 (zoom 8) and shift 2 (zoom 2).
/// Pure: no frames. The zones are read from the state; the expected level is the zone's finest level, capped at L1.
#[test]
fn mc7_level_at_is_min_of_hi_at_and_level_1() {
    for (zoom, shift) in [(8.0f32, 0u8), (2.0, 2)] {
        let st = state(zoom);
        assert_eq!(st.shift, shift, "the zoom gives shift {shift}");
        // One cell per zone the state has (the grid is coarse enough to hit each zone).
        let mut seen = [false; 4];
        for y in (0..512).step_by(8) {
            for x in (0..512).step_by(8) {
                let cell = IVec2::new(x, y);
                let zone = st.zone_of(cell) as usize;
                if std::mem::replace(&mut seen[zone], true) {
                    continue;
                }
                let finest = (3 - zone as i32 - shift as i32).max(0) as u8;
                let want = Lod(finest.min(1));
                assert_eq!(ComfortMap::level_at(&st, cell), want, "zone {zone} at shift {shift}, cell {cell}");
                assert_eq!(ComfortMap::level_at(&st, cell), st.hi_at(cell).min(Lod::L1), "level_at is min(hi_at, L1)");
            }
        }
        let zones = if shift == 0 { 4 } else { 2 };
        assert!(seen[..zones].iter().all(|&s| s), "every zone of shift {shift} was checked: {seen:?}");
    }
}

/// MC-8: comfort is allocated on levels 0 and 1 only: the level-2 and level-3 textures of the comfort map, the static
/// baseline and the still maps are empty, and the level-1 texture is not.
/// Pure: no frames.
#[test]
fn mc8_comfort_textures_have_no_level_2_or_3() {
    let st = state(8.0);
    let comfort = ComfortMap::new(&st);
    let base = StaticBase::new(&st);
    let still = StillMaps::new(&st);
    for g in 0..2 {
        for (name, bytes) in [
            ("comfort map", comfort.layers[g].bytes()),
            ("static baseline", base.comfort[g].bytes()),
            ("still comfort", still.comfort[g].bytes()),
        ] {
            assert_eq!(bytes[2], 0, "{name}, group {g}: level 2 is empty");
            assert_eq!(bytes[3], 0, "{name}, group {g}: level 3 is empty");
            assert!(bytes[1] > 0, "{name}, group {g}: level 1 is allocated");
        }
    }
}

fn comfort_app() -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin { size: WS, comfort_every: 1, comfort_offset: 0, lod: settings(), ..MapsPlugin::default() })
        .insert_resource(Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

fn run_one_tick(app: &mut App) {
    let target = app.world().resource::<SimTick>().0 + 1;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

/// MC-9: a moving source in zone A lands on its level-1 texels with the ring formula. A 1 x 1-cell source of 0.8 at the
/// middle of a level-1 texel (cells 256..=259, so its ring of 8 cells stays inside the texel): the texel holds
/// (0.8 + 8 x 0.4) / 16 = 0.25. One frame, comfort every frame.
#[test]
fn mc9_moving_source_lands_on_its_level_1_texel_with_the_ring_formula() {
    let mut app = comfort_app();
    // Cell 257 is the middle of the texel (256..=259, 256..=259); a cell is 0.1 m, so its centre is cell / 10 + 0.05.
    app.world_mut().spawn((Transform2 { pos: Vec2::new(25.75, 25.75), size: 1.0, layer: Layer::Ground, rot: 0.0 }, ComfortSource::new(0.8)));
    run_one_tick(&mut app);
    let st = app.world().resource::<LodState>().clone();
    let map = app.world().resource::<ComfortMap>();
    let got = map.layers[0].get(&st, Lod::L1, IVec2::new(257, 257)).expect("the texel is in the level-1 window");
    let want = (0.8 + 8.0 * 0.4) / 16.0;
    assert!((got - want).abs() <= 1e-6, "level-1 texel {got}, want {want}");
    // Every cell of that texel reads the same value at level_at.
    for y in 256..260 {
        for x in 256..260 {
            let read = map.read(&st, CollisionLayer::Ground, IVec2::new(x, y));
            assert!((read - want).abs() <= 1e-6, "cell ({x}, {y}) reads {read}");
        }
    }
}

/// MC-8, after a frame: the maps' systems allocate and refill the textures, and the empty levels stay empty.
#[test]
fn mc8b_comfort_textures_stay_without_level_2_or_3_after_a_frame() {
    let mut app = comfort_app();
    run_one_tick(&mut app);
    let comfort = app.world().resource::<ComfortMap>();
    let base = app.world().resource::<StaticBase>();
    let still = app.world().resource::<StillMaps>();
    for g in 0..2 {
        for (name, bytes) in [
            ("comfort map", comfort.layers[g].bytes()),
            ("static baseline", base.comfort[g].bytes()),
            ("still comfort", still.comfort[g].bytes()),
        ] {
            assert_eq!((bytes[2], bytes[3]), (0, 0), "{name}, group {g}: levels 2 and 3 are empty after a frame");
            assert!(bytes[1] > 0, "{name}, group {g}: level 1 is allocated");
        }
    }
}
