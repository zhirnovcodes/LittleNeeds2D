//! P-busy-1 and P-busy-2: a one-chunk camera move redoes only the chunks it changed. Headless apps, LOD on, a 512 x 512
//! map at zoom 8 (the window of level 3 covers 384 cells of it, so the move changes zone A's edge only). The camera
//! starts on cell 256 and moves 64 cells right, from chunk 4 to chunk 5. At most 3 updates per app.

use std::collections::BTreeSet;
use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, LodState, Viewport};
use ln_core::{CorePlugin, IVec2, Layer, LayerGroup, Lod, SimTick, TexRect, Transform2, Vec2, WorldSize};
use maps::{DensityMap, MapsPlugin};
use physics::busy::BusyChunks;
use physics::{Dynamic, PhysicsConfig, PhysicsPlugin, RigidBody};

/// One tick per update: 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;
/// Camera centre at cell 256 (chunk 4), and one chunk to the right (cell 320, chunk 5). One metre is 10 cells.
const FROM: f32 = 25.6;
const TO: f32 = 32.0;

fn world() -> WorldSize {
    WorldSize { w: 512, h: 512 }
}

fn app_at(centre_x: f32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: world(),
            comfort_every: 1,
            comfort_offset: 0,
            lod: LodSettings { enabled: true, ..LodSettings::default() },
            ..MapsPlugin::default()
        })
        .add_plugins(PhysicsPlugin { config: PhysicsConfig::default() })
        .insert_resource(Viewport { centre: Vec2::new(centre_x, FROM), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// Runs until one more tick has completed. Returns the updates it took.
fn run_one(app: &mut App) -> u32 {
    let target = app.world().resource::<SimTick>().0 + 1;
    let mut frames = 0;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
        frames += 1;
    }
    frames
}

fn set_centre(app: &mut App, x: f32) {
    app.insert_resource(Viewport { centre: Vec2::new(x, FROM), size_m: Vec2::ZERO, zoom: 8.0 });
}

/// A moving body with no velocity: density 1, 4 x 4 cells, at `pos` metres.
fn body(app: &mut App, pos: Vec2) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 { pos, size: 4.0, layer: Layer::Ground, rot: 0.0 },
            RigidBody::on(1.0, LayerGroup::Lower),
            Dynamic { inertia: 1.0, velocity: Vec2::ZERO, friction: 0.0 },
        ))
        .id()
}

/// The chunk origins (cells) of a set of rects.
fn origins(rects: &[TexRect]) -> BTreeSet<(i32, i32)> {
    rects.iter().map(|r| (r.x0, r.y0)).collect()
}

/// P-busy-1: after a one-chunk move with no bodies, busy.todo holds the chunks whose finest level changed plus the
/// chunks of the newly exposed level-3 column, and at most their neighbours. Never all the chunks.
#[test]
fn p_busy_1_move_redoes_only_changed_chunks() {
    let mut app = app_at(FROM);
    let mut frames = run_one(&mut app);
    let before = app.world().resource::<LodState>().clone();
    let all = origins(&app.world().resource::<BusyChunks>().todo);
    assert_eq!(all.len(), 64, "the first redo covers every chunk of the 512 map");

    set_centre(&mut app, TO);
    frames += run_one(&mut app);
    assert!(frames <= 3, "P-busy-1: {frames} updates after set-up");
    let after = app.world().resource::<LodState>().clone();
    let todo = origins(&app.world().resource::<BusyChunks>().todo);

    let mut want = BTreeSet::new();
    for cy in 0..8 {
        for cx in 0..8 {
            let c = IVec2::new(cx * 64, cy * 64);
            if before.hi_at(c) != after.hi_at(c) {
                want.insert((c.x, c.y));
            }
        }
    }
    let (old3, new3) = (before.window_rect(Lod::L3), after.window_rect(Lod::L3));
    for cy in 0..8 {
        for cx in 0..8 {
            let c = IVec2::new(cx * 64, cy * 64);
            let in_new = new3.contains(c.x, c.y);
            if in_new && !old3.contains(c.x, c.y) {
                want.insert((c.x, c.y));
            }
        }
    }
    assert!(!want.is_empty(), "the move changes some chunks");
    assert!(want.is_subset(&todo), "P-busy-1: every changed and exposed chunk is redone");
    // Exposed chunks are marked with the push-out margin, so their direct neighbours may be redone too.
    let near = |&(x, y): &(i32, i32)| want.iter().any(|&(wx, wy)| (x - wx).abs() <= 64 && (y - wy).abs() <= 64);
    assert!(todo.iter().all(near), "P-busy-1: only changed chunks and their neighbours are redone");
    assert!(todo.len() < 64, "P-busy-1: not every chunk is redone");
}

/// P-busy-2: after a one-chunk move with a body, the density at every texel of every window equals a fresh build at
/// the new camera (a full redo).
#[test]
fn p_busy_2_move_matches_a_full_redo() {
    let body_at = Vec2::new(30.0, 25.6);
    let mut moved = app_at(FROM);
    body(&mut moved, body_at);
    let mut frames = run_one(&mut moved);
    set_centre(&mut moved, TO);
    frames += run_one(&mut moved);
    assert!(frames <= 3, "P-busy-2: {frames} updates after set-up");

    let mut fresh = app_at(TO);
    body(&mut fresh, body_at);
    assert!(run_one(&mut fresh) <= 3, "P-busy-2: the fresh app takes at most 3 updates");

    let st = moved.world().resource::<LodState>().clone();
    assert_eq!(st, *fresh.world().resource::<LodState>(), "same LOD state after the move");
    let (a, b) = (moved.world().resource::<DensityMap>(), fresh.world().resource::<DensityMap>());
    let mut checked = 0;
    for c in 0..2 {
        for y in 0..512 {
            for x in 0..512 {
                let cell = IVec2::new(x, y);
                for k in Lod::ALL {
                    let (va, vb) = (a.layers[c].get(&st, k, cell), b.layers[c].get(&st, k, cell));
                    match (va, vb) {
                        (Some(p), Some(q)) => {
                            assert!((p - q).abs() <= 1e-5, "P-busy-2: layer {c} level {k:?} cell {cell}: {p} vs {q}");
                            checked += 1;
                        }
                        (None, None) => {}
                        _ => panic!("P-busy-2: layer {c} level {k:?} cell {cell}: one has a value, one not"),
                    }
                }
            }
        }
    }
    assert!(checked > 0, "P-busy-2: some texels are inside the windows");
}
