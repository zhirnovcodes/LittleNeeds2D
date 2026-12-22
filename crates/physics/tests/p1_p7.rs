//! P1–P7. Each test builds its own headless App: TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin,
//! one tick per update (as maps' M-tests do). Every test runs at most 3 frames and checks a formula or a
//! direction, never where bodies end up after a long run.

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{to_texel, texel_centre, CorePlugin, IVec2, Lod, Layer, SimSpeed, SimTick, Transform2, Vec2};
use maps::{footprint, CollisionLayer, CollisionMask, DensityMap, MapsPlugin, PushOutMap, WorldSize};
use physics::scenario::{spawn_body, spawn_pile, spawn_rock};
use physics::{Coverage, Dynamic, MoveIntent, PhysicsConfig, PhysicsPlugin};

/// One tick per update: 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;
const DT: f32 = 1.0 / 30.0;

fn app_with(size: WorldSize, seed: u64) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// Runs until `n` more ticks have completed (the first update after start can run no tick).
fn run(app: &mut App, n: u64) {
    let target = tick(app) + n;
    while tick(app) < target {
        app.update();
    }
}

fn tick(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

fn pos(app: &App, e: Entity) -> Vec2 {
    app.world().get::<Transform2>(e).unwrap().pos
}

fn vel(app: &App, e: Entity) -> Vec2 {
    app.world().get::<Dynamic>(e).unwrap().velocity
}

fn black() -> ln_core::Rgba8 {
    ln_core::Rgba8::rgb(0, 0, 0)
}

/// P1: one frame after 20 bodies are piled on one texel, the push around the pile points outward, and every
/// body has moved off the pile's centre. (The push shifts positions; it is never put into velocity.)
#[test]
fn p1_pile_up_pushes_outward() {
    let ws = WorldSize { w: 64, h: 64 };
    let mut app = app_with(ws, 1);
    let c = texel_centre(IVec2::new(32, 32));
    spawn_pile(app.world_mut(), c, 20);
    run(&mut app, 1);

    let pm = app.world().resource::<PushOutMap>();
    let g = &pm.layers[CollisionLayer::Ground as usize];
    // The push is a density gradient across texel sides: the four side neighbours get it.
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let p = *g.texel_ref(Lod::L3, IVec2::new(32 + dx, 32 + dy));
        let out = Vec2::new(dx as f32, dy as f32);
        assert!(Vec2::new(p[0], p[1]).dot(out) > 0.0, "P1: push at ({dx},{dy}) does not point away from the pile: {p:?}");
    }
    let mut q = app.world_mut().query::<&Transform2>();
    for t in q.iter(app.world()) {
        assert!(t.pos.distance(c) > 0.0, "P1: a body is still on the pile's centre");
    }
}

/// P2: a walker pressed into a static rock gets a push out of the rock, and its centre stays outside.
#[test]
fn p2_rock_pushes_a_walker_out() {
    let ws = WorldSize::V0;
    let mut app = app_with(ws, 2);
    let rock = spawn_rock(app.world_mut(), Vec2::new(12.8, 8.0), 20.0, CollisionMask::GROUND);
    let rock_fp = footprint(app.world().get::<Transform2>(rock).unwrap().pos, 20.0, ws);
    // The walker overlaps the rock's west edge and walks east into it.
    let e = spawn_body(app.world_mut(), Vec2::new(11.6, 8.0), 2.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, black());
    app.world_mut().entity_mut(e).insert(MoveIntent { target: Vec2::new(22.0, 8.0), speed: 1.0 });
    for frame in 0..3 {
        app.update();
        let c = to_texel(pos(&app, e));
        assert!(!rock_fp.contains(c.x, c.y), "P2: the walker's centre entered the rock on frame {frame}");
    }
    let cov = Coverage::new(pos(&app, e), 2.0, Lod::L3, ws);
    let st = app.world().resource::<lod::LodState>().clone();
    let p = physics::sample_push_at(app.world().resource::<PushOutMap>(), &st, CollisionLayer::Ground, cov);
    assert!(p.x < 0.0, "P2: the push on the walker does not point out of the rock (west): {p:?}");
}

/// P3: one frame of friction: v = v0 x exp(-friction x dt), and the body moves v x dt.
#[test]
fn p3_friction_one_frame() {
    let mut app = app_with(WorldSize::V0, 3);
    let start = Vec2::new(5.0, 5.0);
    let e = spawn_body(app.world_mut(), start, 1.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::new(1.0, 0.0), black());
    run(&mut app, 1);
    let v = (-2.0 * DT).exp();
    assert!((vel(&app, e).x - v).abs() < 1e-5 && vel(&app, e).y == 0.0, "P3: velocity {:?}, expected ({v}, 0)", vel(&app, e));
    let moved = pos(&app, e) - start;
    assert!((moved.x - v * DT).abs() < 1e-5 && moved.y.abs() < 1e-6, "P3: moved {moved:?}, expected ({}, 0)", v * DT);
}

/// A lone body with a MoveIntent, after one tick at x1. Returns (body, start, target, app).
fn one_intent(start: Vec2, target: Vec2, speed: f32) -> (Entity, App) {
    let mut app = app_with(WorldSize::V0, 4);
    let e = spawn_body(app.world_mut(), start, 1.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, black());
    app.world_mut().entity_mut(e).insert(MoveIntent { target, speed });
    (e, app)
}

/// The velocity after the first tick from rest: the wanted velocity times k = min(move_gain x dt / inertia, 1),
/// then one tick of friction.
fn first_tick_velocity(want: Vec2) -> Vec2 {
    let cfg = PhysicsConfig::default();
    let k = (cfg.move_gain * DT).min(1.0);
    want * k * (-2.0 * DT).exp()
}

/// P4a: far from the target (3 m at 1 m/s): one frame moves the body toward it at the formula's speed.
#[test]
fn p4_far_target_moves_closer() {
    let (start, target) = (Vec2::new(5.0, 5.0), Vec2::new(8.0, 5.0));
    let (e, mut app) = one_intent(start, target, 1.0);
    run(&mut app, 1);
    let want = first_tick_velocity(Vec2::new(1.0, 0.0));
    assert!((vel(&app, e) - want).length() < 1e-5, "P4: velocity {:?}, expected {want:?}", vel(&app, e));
    assert!(pos(&app, e).distance(target) < start.distance(target), "P4: not closer");
    assert!(vel(&app, e).length() <= 1.0, "P4: faster than the intent");
}

/// P4b: inside the arrive radius (0.3 m < arrive 0.5 m), the wanted speed is cut to speed x dist / arrive.
#[test]
fn p4_inside_arrive_slows_down() {
    let (start, target) = (Vec2::new(5.0, 5.0), Vec2::new(5.3, 5.0));
    let (e, mut app) = one_intent(start, target, 1.0);
    run(&mut app, 1);
    let arrive = PhysicsConfig::default().arrive;
    let want = first_tick_velocity(Vec2::new(0.3 / arrive, 0.0));
    assert!((vel(&app, e) - want).length() < 1e-5, "P4: velocity {:?}, expected {want:?}", vel(&app, e));
    let after = pos(&app, e);
    assert!(after.x > start.x && after.x < target.x, "P4: overshot or did not move: {after:?}");
}

/// P4c: on the target (closer than 1 cm): no wanted velocity, the body stays where it is.
#[test]
fn p4_on_target_stays() {
    let start = Vec2::new(5.0, 5.0);
    let (e, mut app) = one_intent(start, start + Vec2::new(0.005, 0.0), 1.0);
    run(&mut app, 1);
    assert_eq!(vel(&app, e), Vec2::ZERO);
    assert_eq!(pos(&app, e), start);
}

/// P5: Lower never pushes Higher. A Crowd body beside a Ground pile gets an exact zero push and does not move.
#[test]
fn p5_layers_apart() {
    let mut app = app_with(WorldSize::V0, 5);
    let c = texel_centre(IVec2::new(100, 60));
    spawn_pile(app.world_mut(), c, 20);
    let crowd = spawn_body(app.world_mut(), c, 1.0, Layer::Crowd, 1.0, 1.0, 2.0, Vec2::ZERO, black());
    let before = pos(&app, crowd);
    run(&mut app, 1);
    let fp = footprint(before, 1.0, WorldSize::V0);
    let sample = physics::sample_push(app.world().resource::<PushOutMap>(), CollisionLayer::Crowd, fp);
    assert_eq!(sample, Vec2::ZERO, "P5: the Crowd body's push sample is not exactly 0");
    assert_eq!(pos(&app, crowd), before, "P5: the Crowd body moved");

    let dm = app.world().resource::<DensityMap>();
    let crowd_map = &dm.layers[CollisionLayer::Crowd as usize];
    let total: f32 = crowd_map.level(Lod::L3).iter().sum();
    assert_eq!(total, 1.0, "P5: the Crowd density map holds {total}, not only its own density 1");
    assert_eq!(*crowd_map.texel_ref(Lod::L3, IVec2::new(fp.x0, fp.y0)), 1.0, "P5: own texel not 1");

    // Rocks: a small rock (GROUND) and a high rock (BOTH), density 50.
    let mut app = app_with(WorldSize::V0, 5);
    let small_pos = Vec2::new(20.0, 4.0);
    let high_pos = Vec2::new(8.0, 12.0);
    spawn_rock(app.world_mut(), small_pos, 20.0, CollisionMask::GROUND);
    spawn_rock(app.world_mut(), high_pos, 20.0, CollisionMask::BOTH);
    run(&mut app, 1);
    // Texels each rock covers fully. Density is a pyramid (full at the centre, edge_share at the edge),
    // so the check is presence on the right layers, at least the edge value.
    let full = |pos: Vec2| {
        let cov = Coverage::new(pos, 20.0, Lod::L3, WorldSize::V0);
        cov.rect.cells().filter(move |&(x, y)| cov.weight(x, y) >= 1.0).collect::<Vec<_>>()
    };
    let (small_full, high_full) = (full(small_pos), full(high_pos));
    let dm = app.world().resource::<DensityMap>();
    let (g, cm) = (&dm.layers[CollisionLayer::Ground as usize], &dm.layers[CollisionLayer::Crowd as usize]);
    for &(x, y) in &small_full {
        assert!(*g.texel_ref(Lod::L3, IVec2::new(x, y)) >= 50.0 * 0.5 - 1e-3, "P5: small rock missing from Ground at ({x},{y})");
        assert_eq!(*cm.texel_ref(Lod::L3, IVec2::new(x, y)), 0.0, "P5: small rock appears in Crowd at ({x},{y})");
    }
    for &(x, y) in &high_full {
        assert!(*g.texel_ref(Lod::L3, IVec2::new(x, y)) >= 50.0 * 0.5 - 1e-3, "P5: high rock missing from Ground at ({x},{y})");
        assert!(*cm.texel_ref(Lod::L3, IVec2::new(x, y)) >= 50.0 * 0.5 - 1e-3, "P5: high rock missing from Crowd at ({x},{y})");
    }

    // On the Crowd layer the high rock pushes out (west of it, west) and the small rock does not push at all.
    let pm = app.world().resource::<PushOutMap>();
    let crowd_push = &pm.layers[CollisionLayer::Crowd as usize];
    let west_of_high = footprint(high_pos, 20.0, WorldSize::V0).x0 - 1;
    let p = *crowd_push.texel_ref(Lod::L3, IVec2::new(west_of_high, to_texel(high_pos).y));
    assert!(p[0] < 0.0, "P5: the high rock does not push Crowd bodies out: {p:?}");
    for &(x, y) in &small_full {
        let p = *crowd_push.texel_ref(Lod::L3, IVec2::new(x, y));
        assert_eq!((p[0], p[1]), (0.0, 0.0), "P5: the small rock pushes on Crowd at ({x},{y})");
    }
}

/// Where a 3 m intent body is after one frame at `speed`, and how many ticks that frame ran.
fn one_frame_at(speed: SimSpeed, start: Vec2, target: Vec2) -> (u64, Vec2) {
    let (e, mut app) = one_intent(start, target, 1.0);
    // The first update starts the clock and runs no tick; then one frame of 1/30 s real time.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    app.insert_resource(speed);
    app.update();
    let t0 = tick(&app);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app.update();
    (tick(&app) - t0, pos(&app, e))
}

/// Where the same body is after `n` ticks at x1.
fn ticks_at_x1(n: u64, start: Vec2, target: Vec2) -> Vec2 {
    let (e, mut app) = one_intent(start, target, 1.0);
    run(&mut app, n);
    pos(&app, e)
}

/// P7: P4 at x2 and x3: one frame runs 2 or 3 ticks (x4 would be 4 ticks, over the 3-tick limit), and lands exactly where
/// 2 or 3 ticks at x1 land.
#[test]
fn p7_speed_runs_more_ticks_per_frame_same_result() {
    for (speed, n) in [(SimSpeed::X2, 2u64), (SimSpeed::X3, 3)] {
        for (start, target) in [
            (Vec2::new(5.0, 5.0), Vec2::new(8.0, 5.0)),
            (Vec2::new(5.0, 5.0), Vec2::new(5.3, 5.0)),
            (Vec2::new(5.0, 5.0), Vec2::new(5.005, 5.0)),
        ] {
            let (ran, p) = one_frame_at(speed, start, target);
            assert_eq!(ran, n, "P7: {speed:?} ran {ran} ticks in one frame");
            let q = ticks_at_x1(n, start, target);
            assert!((p - q).length() < 1e-5, "P7: {speed:?} to {target:?}: {p:?} vs {n} ticks at x1 {q:?}");
            assert!(p.distance(target) <= start.distance(target), "P7: {speed:?} moved away from {target:?}");
        }
    }
}
