//! Headless run: a testkit world, random rocks written straight into the density map (no physics),
//! random requests filed after a grid warm-up. Prints JSON lines only: one every 50 ticks and a summary.
//!   cargo run -p pathfinding --release --example run -- --requests 1000 --rocks 20 --ticks 300
//!   cargo run -p pathfinding --release --example run -- --requests 1000 --rocks 20 --ticks 300 --lod --world 1024 --zoom 6
//! With --lod the camera moves along a fixed diagonal and the JSON adds solves_per_level and refined.

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, LodState, Reduce, Viewport};
use ln_core::{CorePlugin, IVec2, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{collision_of, CollisionLayer, DensityMap, MapsPlugin, WorldSize};
use pathfinding::{NavConfig, Path, PathMetrics, PathRequest, PathStatus, PathfindingPlugin};
use serde_json::json;

const TICK_NS: u64 = 33_333_334;
const REPORT_EVERY: u64 = 50;
const ROCK_DENSITY: f32 = 50.0;
const SEED: u64 = 7;
/// Ticks per camera step along the fixed path.
const CAMERA_STEP: u64 = 30;

struct Args {
    requests: u32,
    rocks: u32,
    ticks: u64,
    lod: bool,
    world: u32,
    zoom: f32,
}

fn parse_args() -> Args {
    let mut a = Args { requests: 1000, rocks: 20, ticks: 300, lod: false, world: 0, zoom: 8.0 };
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--requests" => a.requests = args[i + 1].parse().expect("--requests takes an integer"),
            "--rocks" => a.rocks = args[i + 1].parse().expect("--rocks takes an integer"),
            "--ticks" => a.ticks = args[i + 1].parse().expect("--ticks takes an integer"),
            "--world" => a.world = args[i + 1].parse().expect("--world takes an integer"),
            "--zoom" => a.zoom = args[i + 1].parse().expect("--zoom takes a number"),
            "--lod" => {
                a.lod = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        i += 2;
    }
    if a.world == 0 {
        a.world = if a.lod { 1024 } else { 256 };
    }
    a
}

/// The camera at fraction f of the fixed diagonal, in metres.
fn camera(ws: WorldSize, step: u64, of: u64) -> Vec2 {
    let f = if of <= 1 { 0.0 } else { step as f32 / (of - 1) as f32 };
    let fx = 0.2 + 0.6 * f;
    Vec2::new(ws.w as f32 * fx / 10.0, ws.h as f32 * fx / 10.0)
}

/// Square rocks, 10 to 30 cells a side, density 50 on both collision layers, written at each cell's finest level and
/// then downsampled with Max (a static wall stays a wall at every level).
fn place_rocks(world: &mut World, ws: WorldSize, rocks: u32) {
    let st = world.resource::<LodState>().clone();
    let mut rng = SimRng::from_seed(SEED ^ 0x5EED);
    let mut dens = world.resource_mut::<DensityMap>();
    for _ in 0..rocks {
        let side = rng.range_u32(10, 31) as i32;
        let x0 = rng.range_u32(0, ws.w) as i32;
        let y0 = rng.range_u32(0, ws.h) as i32;
        for layer in dens.layers.iter_mut() {
            for y in y0.max(0)..(y0 + side).min(ws.h as i32) {
                for x in x0.max(0)..(x0 + side).min(ws.w as i32) {
                    layer.write(&st, IVec2::new(x, y), |v| *v = ROCK_DENSITY);
                }
            }
        }
    }
    for layer in dens.layers.iter_mut() {
        layer.downsample(&st, Reduce::Max);
    }
}

fn run_one_tick(app: &mut App, lod: bool, ws: WorldSize, target_ticks: u64) {
    let target = app.world().resource::<SimTick>().0 + 1;
    while app.world().resource::<SimTick>().0 < target {
        if lod {
            let step = app.world().resource::<SimTick>().0 / CAMERA_STEP;
            let of = (target_ticks / CAMERA_STEP).max(2);
            let c = camera(ws, step.min(of - 1), of);
            app.insert_resource(Viewport { centre: c, size_m: Vec2::ZERO, zoom: 8.0 });
        }
        app.update();
    }
}

fn main() {
    let a = parse_args();
    let ws = if a.lod { WorldSize { w: a.world, h: a.world } } else { WorldSize::V0 };

    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: 15,
            comfort_offset: 0,
            lod: LodSettings { enabled: a.lod, ..LodSettings::default() },
            ..MapsPlugin::default()
        })
        .add_plugins(PathfindingPlugin)
        .insert_resource(Viewport { centre: camera(ws, 0, 1), size_m: Vec2::ZERO, zoom: a.zoom })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));

    // Startup allocates the map textures; the rocks are written before the first tick.
    app.world_mut().run_schedule(bevy_app::Startup);
    let nav_every = app.world().resource::<NavConfig>().nav_every;
    spawn_random(app.world_mut(), ws, a.requests, SEED);
    place_rocks(app.world_mut(), ws, a.rocks);

    // Warm-up: one full refresh of the nav grid before any request is filed.
    for _ in 0..nav_every {
        run_one_tick(&mut app, a.lod, ws, a.ticks);
    }

    // File one request per body: random goal, layer from the body's group.
    let mut rng = SimRng::from_seed(SEED ^ 0xABCD);
    let bodies: Vec<(Entity, CollisionLayer)> = {
        let world = app.world_mut();
        let mut q = world.query::<(Entity, &Transform2)>();
        q.iter(&*world).take(a.requests as usize).map(|(e, t)| (e, collision_of(t.layer.group()))).collect()
    };
    for (e, layer) in &bodies {
        let goal = Vec2::new(rng.range_f32(0.5, ws.w as f32 / 10.0 - 0.5), rng.range_f32(0.5, ws.h as f32 / 10.0 - 0.5));
        app.world_mut().entity_mut(*e).insert(PathRequest { goal, layer: *layer });
    }

    let mut total_solve_ms = 0.0f64;
    let mut max_solve_ms = 0.0f64;
    let mut total_solved = 0u64;
    let start_tick = app.world().resource::<SimTick>().0;
    for t in 1..=a.ticks {
        run_one_tick(&mut app, a.lod, ws, a.ticks);
        let m = app.world().resource::<PathMetrics>().clone();
        total_solve_ms += m.solve_ms;
        max_solve_ms = max_solve_ms.max(m.solve_ms);
        total_solved += m.solved_this_tick as u64;
        if t % REPORT_EVERY == 0 {
            let mut line = json!({
                "tick": t,
                "solve_ms": round3(m.solve_ms),
                "nav_ms": round3(m.nav_ms),
                "solved": m.solved_this_tick,
                "fast_paths": m.fast_paths,
                "astar": m.astar,
                "failed": m.failed,
                "queued": m.queued,
            });
            if a.lod {
                line["solves_per_level"] = json!(m.solves_per_level);
                line["refined"] = json!(m.refined);
            }
            println!("{line}");
        }
    }

    let (mut ready, mut arrived, mut queued, mut failed) = (0u32, 0u32, 0u32, 0u32);
    {
        let world = app.world_mut();
        let mut q = world.query::<&Path>();
        for p in q.iter(&*world) {
            match p.status {
                PathStatus::Ready => ready += 1,
                PathStatus::Arrived => arrived += 1,
                PathStatus::Queued => queued += 1,
                PathStatus::Failed => failed += 1,
            }
        }
    }
    let m = app.world().resource::<PathMetrics>().clone();
    let elapsed_ticks = app.world().resource::<SimTick>().0 - start_tick;
    let mut summary = json!({
        "requests": bodies.len(),
        "rocks": a.rocks,
        "lod": a.lod,
        "world": ws.w,
        "ticks": elapsed_ticks,
        "ready": ready,
        "arrived": arrived,
        "queued": queued,
        "failed": failed,
        "solved_total": total_solved,
        "fast_paths": m.fast_paths,
        "astar": m.astar,
        "failed_solves": m.failed,
        "max_expanded": m.max_expanded,
        "solve_ms_total": round3(total_solve_ms),
        "solve_ms_max_tick": round3(max_solve_ms),
    });
    if a.lod {
        summary["solves_per_level"] = json!(m.solves_per_level);
        summary["refined"] = json!(m.refined);
    }
    println!("{}", json!({ "summary": summary }));
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
