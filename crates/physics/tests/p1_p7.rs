//! P1–P7. Each test builds its own headless App: TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin,
//! one tick per update (as maps' M-tests do).

use std::collections::HashSet;
use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{to_texel, texel_centre, CorePlugin, IVec2, Layer, SimSpeed, SimTick, Transform2, Vec2};
use maps::{footprint, CollisionLayer, CollisionMask, DensityMap, MapsPlugin, PushOutMap, WorldSize};
use physics::scenario::{spawn_body, spawn_pile, spawn_random, spawn_rock};
use physics::{Dynamic, MoveIntent, PhysicsPlugin, RigidBody};

/// One tick per update: 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;
const DT: f32 = 1.0 / 30.0;

fn app_with(size: WorldSize, seed: u64) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size, comfort_every: 15, comfort_offset: 0 })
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

/// P1: 20 bodies in one texel spread out within 2 sim s.
#[test]
fn p1_pile_up_spreads() {
    let ws = WorldSize { w: 64, h: 64 };
    let mut app = app_with(ws, 1);
    spawn_pile(app.world_mut(), texel_centre(IVec2::new(32, 32)), 20);
    run(&mut app, 60);

    let max = app.world().resource::<DensityMap>().layers[CollisionLayer::Ground as usize]
        .as_slice()
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(max <= 2.0, "P1: a texel holds density {max} after 2 s (more than 2 bodies)");

    let mut q = app.world_mut().query::<&Transform2>();
    let texels: HashSet<IVec2> = q.iter(app.world()).map(|t| to_texel(t.pos)).collect();
    assert!(texels.len() >= 15, "P1: bodies cover only {} distinct texels", texels.len());
}

/// P2: a static rock holds walkers at normal speed. Walker centres never enter the rock's footprint.
#[test]
fn p2_rock_holds_walker() {
    let ws = WorldSize::V0;
    let mut app = app_with(ws, 2);
    let rock = spawn_rock(app.world_mut(), Vec2::new(12.8, 8.0), 20.0, maps::CollisionMask::GROUND);
    let rock_fp = footprint(app.world().get::<Transform2>(rock).unwrap().pos, 20.0, ws);
    for i in 0..10 {
        let y = 6.0 + 0.4 * i as f32;
        let e = spawn_body(app.world_mut(), Vec2::new(3.0, y), 2.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, ln_core::Rgba8::rgb(0, 0, 0));
        app.world_mut().entity_mut(e).insert(MoveIntent { target: Vec2::new(22.0, y), speed: 1.0 });
    }
    for step in 0..300 {
        app.update();
        let mut q = app.world_mut().query::<(&Transform2, &Dynamic)>();
        for (t, d) in q.iter(app.world()) {
            assert!(t.pos.is_finite() && d.velocity.is_finite(), "P2: non-finite body at step {step}");
            let c = to_texel(t.pos);
            assert!(!rock_fp.contains(c.x, c.y), "P2: a walker centre entered the rock at step {step}: texel {c:?}, rock {rock_fp:?}");
        }
    }
}

/// P3: a body with friction stops within 5 % of the expected distance.
#[test]
fn p3_friction_stops_body() {
    let mut app = app_with(WorldSize::V0, 3);
    let start = Vec2::new(5.0, 5.0);
    let e = spawn_body(app.world_mut(), start, 1.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::new(1.0, 0.0), ln_core::Rgba8::rgb(0, 0, 0));
    let r = (-2.0 * DT).exp();
    let expected = DT * r / (1.0 - r);
    let mut stopped = false;
    for _ in 0..5000 {
        app.update();
        if app.world().get::<Dynamic>(e).unwrap().velocity == Vec2::ZERO {
            stopped = true;
            break;
        }
    }
    assert!(stopped, "P3: the body never stopped");
    let dist = app.world().get::<Transform2>(e).unwrap().pos.x - start.x;
    assert!(
        (dist - expected).abs() <= 0.05 * expected,
        "P3: distance {dist} m, expected {expected} m (5 % = {} m)",
        0.05 * expected
    );
}

/// P4: a body with a 3 m intent at 1 m/s is within 0.1 m of the target by 5 s, and never tops 1.05 m/s.
#[test]
fn p4_move_intent_reaches_target() {
    let mut app = app_with(WorldSize::V0, 4);
    let target = Vec2::new(8.0, 5.0);
    let e = spawn_body(app.world_mut(), Vec2::new(5.0, 5.0), 1.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, ln_core::Rgba8::rgb(0, 0, 0));
    app.world_mut().entity_mut(e).insert(MoveIntent { target, speed: 1.0 });
    let mut top = 0.0f32;
    let deadline = (3.0 / 1.0 + 2.0) / DT as f64;
    while (tick(&app) as f64) < deadline.round() {
        app.update();
        top = top.max(app.world().get::<Dynamic>(e).unwrap().velocity.length());
    }
    let d = (app.world().get::<Transform2>(e).unwrap().pos - target).length();
    assert!(d <= 0.1, "P4: {d} m from the target after 5 s");
    assert!(top <= 1.05, "P4: top speed {top} m/s");
}

/// P5: Lower never pushes Higher. A Crowd body beside a Ground pile gets an exact zero push and does not move.
#[test]
fn p5_layers_apart() {
    let mut app = app_with(WorldSize::V0, 5);
    let c = texel_centre(IVec2::new(100, 60));
    spawn_pile(app.world_mut(), c, 20);
    let crowd = spawn_body(app.world_mut(), c, 1.0, Layer::Crowd, 1.0, 1.0, 2.0, Vec2::ZERO, ln_core::Rgba8::rgb(0, 0, 0));
    let before = app.world().get::<Transform2>(crowd).unwrap().pos;
    run(&mut app, 60);
    let fp = footprint(before, 1.0, WorldSize::V0);
    let sample = physics::sample_push(app.world().resource::<PushOutMap>(), CollisionLayer::Crowd, fp);
    assert_eq!(sample, Vec2::ZERO, "P5: the Crowd body's push sample is not exactly 0");
    assert_eq!(app.world().get::<Transform2>(crowd).unwrap().pos, before, "P5: the Crowd body moved");

    let dm = app.world().resource::<DensityMap>();
    let crowd_map = &dm.layers[CollisionLayer::Crowd as usize];
    let total: f32 = crowd_map.as_slice().iter().sum();
    assert_eq!(total, 1.0, "P5: the Crowd density map holds {total}, not only its own density 1");
    assert_eq!(crowd_map.get(fp.x0 as u32, fp.y0 as u32), 1.0, "P5: own texel not 1");

    // Rocks: a small rock (GROUND) and a high rock (BOTH), density 50, far from the pile.
    let mut app = app_with(WorldSize::V0, 5);
    let small_pos = Vec2::new(20.0, 4.0);
    let high_pos = Vec2::new(8.0, 12.0);
    spawn_rock(app.world_mut(), small_pos, 20.0, CollisionMask::GROUND);
    spawn_rock(app.world_mut(), high_pos, 20.0, CollisionMask::BOTH);
    run(&mut app, 1);
    // Texels each rock covers fully. Density is a pyramid (full at the centre, edge_share at the edge),
    // so the check is presence on the right layers, at least the edge value.
    let full = |pos: Vec2| {
        let cov = physics::Coverage::new(pos, 20.0, WorldSize::V0);
        cov.rect.cells().filter(move |&(x, y)| cov.weight(x, y) >= 1.0).collect::<Vec<_>>()
    };
    let (small_full, high_full) = (full(small_pos), full(high_pos));
    let high_fp = footprint(high_pos, 20.0, WorldSize::V0);
    {
        let dm = app.world().resource::<DensityMap>();
        let (g, c) = (&dm.layers[CollisionLayer::Ground as usize], &dm.layers[CollisionLayer::Crowd as usize]);
        for &(x, y) in &small_full {
            assert!(g.get(x as u32, y as u32) >= 50.0 * 0.5 - 1e-3, "P5: small rock missing from Ground at ({x},{y})");
            assert_eq!(c.get(x as u32, y as u32), 0.0, "P5: small rock appears in Crowd at ({x},{y})");
        }
        for &(x, y) in &high_full {
            assert!(g.get(x as u32, y as u32) >= 50.0 * 0.5 - 1e-3, "P5: high rock missing from Ground at ({x},{y})");
            assert!(c.get(x as u32, y as u32) >= 50.0 * 0.5 - 1e-3, "P5: high rock missing from Crowd at ({x},{y})");
        }
    }

    // A Crowd walker through the small rock passes it; one into the high rock is held.
    let walker_a = spawn_body(app.world_mut(), Vec2::new(16.0, 4.0), 2.0, Layer::Crowd, 1.0, 1.0, 2.0, Vec2::ZERO, ln_core::Rgba8::rgb(0, 0, 0));
    app.world_mut().entity_mut(walker_a).insert(MoveIntent { target: Vec2::new(24.0, 4.0), speed: 1.0 });
    let walker_b = spawn_body(app.world_mut(), Vec2::new(4.0, 12.0), 2.0, Layer::Crowd, 1.0, 1.0, 2.0, Vec2::ZERO, ln_core::Rgba8::rgb(0, 0, 0));
    app.world_mut().entity_mut(walker_b).insert(MoveIntent { target: Vec2::new(14.0, 12.0), speed: 1.0 });
    for step in 0..450 {
        app.update();
        let c = to_texel(app.world().get::<Transform2>(walker_b).unwrap().pos);
        assert!(!high_fp.contains(c.x, c.y), "P5: the Crowd walker entered the high rock at step {step}");
    }
    let pos_a = app.world().get::<Transform2>(walker_a).unwrap().pos;
    assert!(pos_a.x > 21.0, "P5: the Crowd walker did not pass the small rock (at x = {} m)", pos_a.x);
}

/// P6: 10 sim minutes with 2,000 bodies, rocks and random intents. Nothing is NaN, every body is inside.
#[test]
fn p6_long_run_stays_finite_and_inside() {
    let ws = WorldSize::V0;
    let mut app = app_with(ws, 6);
    spawn_random(app.world_mut(), ws, 2000, 6);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let ticks = 18_000u64;
    let mut last_pick = u64::MAX;
    while tick(&app) < ticks {
        let t = tick(&app);
        // Intents are re-picked on every 60th tick of the run.
        if t % 60 == 0 && t != last_pick {
            last_pick = t;
            let mut ids = Vec::new();
            let mut q = app.world_mut().query_filtered::<(bevy_ecs::entity::Entity, &Dynamic), ()>();
            for (e, _) in q.iter(app.world()) {
                ids.push(e);
            }
            let mut rng = ln_core::SimRng::derive(t, 0);
            for e in ids {
                let target = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
                let speed = rng.range_f32(0.5, 1.5);
                app.world_mut().entity_mut(e).insert(MoveIntent { target, speed });
            }
        }
        app.update();
        let mut q = app.world_mut().query::<(&Transform2, &Dynamic)>();
        for (tr, d) in q.iter(app.world()) {
            assert!(tr.pos.is_finite() && d.velocity.is_finite(), "P6: NaN body at tick {t}");
            assert!(tr.pos.x >= 0.0 && tr.pos.x < wm && tr.pos.y >= 0.0 && tr.pos.y < hm, "P6: body outside the world at tick {t}: {:?}", tr.pos);
        }
        let dm = app.world().resource::<DensityMap>();
        let pm = app.world().resource::<PushOutMap>();
        for cl in 0..2 {
            let s: f32 = dm.layers[cl].as_slice().iter().sum();
            assert!(s.is_finite(), "P6: density map {cl} not finite at tick {t}");
            let p: f32 = pm.layers[cl].as_slice().iter().map(|v| v[0] + v[1] + v[2]).sum();
            assert!(p.is_finite(), "P6: push-out map {cl} not finite at tick {t}");
        }
    }
    assert!(tick(&app) >= ticks, "P6: ran only {} ticks", tick(&app));
    assert_eq!(app.world().resource::<physics::PhysicsMetrics>().nan_fixes, 0, "P6: NaN fixes were needed");
}

/// Mean speed and spread (mean distance from the centroid) of the seeded world after 30 sim s at a speed.
fn speed_stats(speed: SimSpeed) -> (f32, f32) {
    let ws = WorldSize::V0;
    let mut app = app_with(ws, 7);
    // Real time in the C1 style: 20 ms frames, so the speed scales how many ticks a frame runs.
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    app.insert_resource(speed);
    app.update();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(20)));
    spawn_random(app.world_mut(), ws, 500, 7);
    while tick(&app) < 900 {
        app.update();
    }
    let mut q = app.world_mut().query::<(&Transform2, &Dynamic, &RigidBody)>();
    let bodies: Vec<(Vec2, Vec2)> = q
        .iter(app.world())
        .filter(|(_, _, rb)| rb.density < 10.0)
        .map(|(t, d, _)| (t.pos, d.velocity))
        .collect();
    let n = bodies.len() as f32;
    let mean_speed = bodies.iter().map(|(_, v)| v.length()).sum::<f32>() / n;
    let centroid = bodies.iter().fold(Vec2::ZERO, |a, (p, _)| a + *p) / n;
    let spread = bodies.iter().map(|(p, _)| (*p - centroid).length()).sum::<f32>() / n;
    (mean_speed, spread)
}

/// P7: the same seeded world at x0.5 and x4 gives mean speed and spread within 10 %.
#[test]
fn p7_speed_invariance() {
    let (s_slow, d_slow) = speed_stats(SimSpeed::X0_5);
    let (s_fast, d_fast) = speed_stats(SimSpeed::X4);
    let rel = |a: f32, b: f32| (a - b).abs() / a.abs().max(b.abs()).max(1e-6);
    assert!(rel(s_slow, s_fast) <= 0.10, "P7: mean speed {s_slow} at x0.5, {s_fast} at x4");
    assert!(rel(d_slow, d_fast) <= 0.10, "P7: spread {d_slow} at x0.5, {d_fast} at x4");
}

