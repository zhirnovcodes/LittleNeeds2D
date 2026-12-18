//! Headless run: a testkit world, random rocks written straight into the density map (no physics),
//! random requests filed after a grid warm-up. Prints JSON lines only: one every 50 ticks and a summary.
//! cargo run -p pathfinding --release --example run -- --requests 1000 --rocks 20 --ticks 300

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{CorePlugin, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{collision_of, CollisionLayer, DensityMap, MapsPlugin, WorldSize};
use pathfinding::{NavConfig, Path, PathMetrics, PathRequest, PathStatus, PathfindingPlugin};
use serde_json::json;

const TICK_NS: u64 = 33_333_334;
const REPORT_EVERY: u64 = 50;
const ROCK_DENSITY: f32 = 50.0;
const SEED: u64 = 7;

fn parse_args() -> (u32, u32, u64) {
    let (mut requests, mut rocks, mut ticks) = (1000u32, 20u32, 300u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--requests" => requests = args[i + 1].parse().expect("--requests takes an integer"),
            "--rocks" => rocks = args[i + 1].parse().expect("--rocks takes an integer"),
            "--ticks" => ticks = args[i + 1].parse().expect("--ticks takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (requests, rocks, ticks)
}

/// Square rocks, 10 to 30 texels a side, density 50 on both collision layers.
fn place_rocks(world: &mut World, ws: WorldSize, rocks: u32) {
    let mut rng = SimRng::from_seed(SEED ^ 0x5EED);
    let mut dens = world.resource_mut::<DensityMap>();
    for _ in 0..rocks {
        let side = rng.range_u32(10, 31) as i32;
        let x0 = rng.range_u32(0, ws.w) as i32;
        let y0 = rng.range_u32(0, ws.h) as i32;
        for layer in dens.layers.iter_mut() {
            for y in y0.max(0)..(y0 + side).min(ws.h as i32) {
                for x in x0.max(0)..(x0 + side).min(ws.w as i32) {
                    *layer.texel_mut(ln_core::Lod::L3, ln_core::IVec2::new(x, y)) = ROCK_DENSITY;
                }
            }
        }
    }
}

fn run_one_tick(app: &mut App) {
    let target = app.world().resource::<SimTick>().0 + 1;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn main() {
    let (requests, rocks, ticks) = parse_args();
    let ws = WorldSize::V0;

    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: 15,
            comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PathfindingPlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));

    let nav_every = app.world().resource::<NavConfig>().nav_every;
    spawn_random(app.world_mut(), ws, requests, SEED);
    place_rocks(app.world_mut(), ws, rocks);

    // Warm-up: one full refresh of the nav grid before any request is filed.
    for _ in 0..nav_every {
        run_one_tick(&mut app);
    }

    // File one request per body: random goal, layer from the body's group.
    let mut rng = SimRng::from_seed(SEED ^ 0xABCD);
    let bodies: Vec<(Entity, CollisionLayer)> = {
        let world = app.world_mut();
        let mut q = world.query::<(Entity, &Transform2)>();
        q.iter(&*world)
            .take(requests as usize)
            .map(|(e, t)| (e, collision_of(t.layer.group())))
            .collect()
    };
    for (e, layer) in &bodies {
        let goal = Vec2::new(rng.range_f32(0.5, 25.0), rng.range_f32(0.5, 15.5));
        app.world_mut().entity_mut(*e).insert(PathRequest { goal, layer: *layer });
    }

    let mut total_solve_ms = 0.0f64;
    let mut max_solve_ms = 0.0f64;
    let mut total_solved = 0u64;
    let start_tick = app.world().resource::<SimTick>().0;
    for t in 1..=ticks {
        run_one_tick(&mut app);
        let m = app.world().resource::<PathMetrics>().clone();
        total_solve_ms += m.solve_ms;
        max_solve_ms = max_solve_ms.max(m.solve_ms);
        total_solved += m.solved_this_tick as u64;
        if t % REPORT_EVERY == 0 {
            println!(
                "{}",
                json!({
                    "tick": t,
                    "solve_ms": round3(m.solve_ms),
                    "nav_ms": round3(m.nav_ms),
                    "solved": m.solved_this_tick,
                    "fast_paths": m.fast_paths,
                    "astar": m.astar,
                    "failed": m.failed,
                    "queued": m.queued,
                })
            );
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
    println!(
        "{}",
        json!({
            "summary": {
                "requests": bodies.len(),
                "rocks": rocks,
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
            }
        })
    );
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
