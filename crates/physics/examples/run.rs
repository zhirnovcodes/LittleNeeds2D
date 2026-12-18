//! Scenarios and the P8 bench. JSON lines only.
//!   cargo run -p physics --release --example run -- --scenario random --bodies 2000 --ticks 600
//!   cargo run -p physics --release --example run -- --bench
//!   cargo run -p physics --release --example run -- --scenario random --bodies 2000 --ticks 600 --lod --world 1024 --zoom 6
//! With --lod the camera moves along a fixed diagonal, and the JSON adds the per-level counters (bodies_per_level,
//! raster_jobs, bytes_moving). Without it, the output is v0's.

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, Viewport};
use ln_core::{texel_centre, CorePlugin, IVec2, SimTick, Vec2};
use maps::{MapsPlugin, WorldSize};
use physics::scenario::{spawn_pile, spawn_random, spawn_rock_wall};
use physics::{PhysicsMetrics, PhysicsPlugin};
use serde_json::json;

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 1;
const BENCH_BODIES: [u32; 3] = [1_000, 10_000, 100_000];
const BENCH_WARM: u64 = 30;
const BENCH_TICKS: u64 = 100;
/// Ticks per camera step along the fixed path.
const CAMERA_STEP: u64 = 30;

/// Lod on: a world of this many cells per side (a multiple of 16). Off: the v0 world.
#[derive(Clone, Copy)]
struct Setup {
    lod: bool,
    world: WorldSize,
    zoom: f32,
}

fn app(seed: u64, s: Setup) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin {
            size: s.world,
            comfort_every: 15,
            comfort_offset: 0,
            lod: LodSettings { enabled: s.lod, ..LodSettings::default() },
            ..MapsPlugin::default()
        })
        .add_plugins(PhysicsPlugin::default())
        .insert_resource(Viewport { centre: camera(s.world, 0, 1), size_m: Vec2::ZERO, zoom: s.zoom })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// The camera at fraction `f` (0..=1) of the fixed diagonal, in metres, over `of` steps.
fn camera(ws: WorldSize, step: u64, of: u64) -> Vec2 {
    let f = if of <= 1 { 0.0 } else { step as f32 / (of - 1) as f32 };
    let fx = 0.2 + 0.6 * f;
    Vec2::new(ws.w as f32 * fx / 10.0, ws.h as f32 * fx / 10.0)
}

fn tick(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Advances until `n` more ticks have run. With lod, the camera steps along the path every CAMERA_STEP ticks.
fn run_ticks(app: &mut App, n: u64, s: Setup) {
    let target = tick(app) + n;
    while tick(app) < target {
        if s.lod {
            let step = tick(app) / CAMERA_STEP;
            let of = (target / CAMERA_STEP).max(2);
            let c = camera(s.world, step.min(of - 1), of);
            app.insert_resource(Viewport { centre: c, size_m: Vec2::ZERO, zoom: s.zoom });
        }
        app.update();
    }
}

fn metrics_json(app: &App, s: Setup) -> serde_json::Value {
    let m = *app.world().resource::<PhysicsMetrics>();
    let mut v = json!({
        "tick": tick(app),
        "sim_s": tick(app) as f64 / 30.0,
        "density_ms": m.density_ms,
        "push_ms": m.push_ms,
        "motion_ms": m.motion_ms,
        "bodies": m.bodies,
        "oversize": m.oversize,
        "max_density": m.max_density,
        "max_speed": m.max_speed,
        "nan_fixes": m.nan_fixes,
    });
    if s.lod {
        v["bodies_per_level"] = json!(m.bodies_per_level);
        v["raster_jobs"] = json!(m.raster_jobs);
        v["bytes_moving"] = json!(m.bytes_moving);
    }
    v
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn setup(args: &[String]) -> Setup {
    let lod = args.iter().any(|a| a == "--lod");
    let side: u32 = arg(args, "--world").and_then(|s| s.parse().ok()).unwrap_or(if lod { 1024 } else { 256 });
    let world = if lod { WorldSize { w: side, h: side } } else { WorldSize::V0 };
    let zoom: f32 = arg(args, "--zoom").and_then(|s| s.parse().ok()).unwrap_or(8.0);
    Setup { lod, world, zoom }
}

fn scenario(args: &[String]) {
    let name = arg(args, "--scenario").unwrap_or_else(|| "random".into());
    let bodies: u32 = arg(args, "--bodies").and_then(|s| s.parse().ok()).unwrap_or(500);
    let ticks: u64 = arg(args, "--ticks").and_then(|s| s.parse().ok()).unwrap_or(600);
    let seed: u64 = arg(args, "--seed").and_then(|s| s.parse().ok()).unwrap_or(SEED);
    let s = setup(args);

    let mut app = app(seed, s);
    match name.as_str() {
        "pileup" => spawn_pile(app.world_mut(), texel_centre(IVec2::new(128, 80)), bodies),
        "wall" => spawn_rock_wall(app.world_mut(), seed),
        _ => spawn_random(app.world_mut(), s.world, bodies, seed),
    }

    let (mut sum_d, mut sum_p, mut sum_m, mut n) = (0.0f64, 0.0f64, 0.0f64, 0u64);
    let mut max_speed = 0.0f32;
    let mut oversize_max = 0u32;
    while tick(&app) < ticks {
        run_ticks(&mut app, 1, s);
        if tick(&app) == 0 {
            continue;
        }
        let m = *app.world().resource::<PhysicsMetrics>();
        sum_d += m.density_ms;
        sum_p += m.push_ms;
        sum_m += m.motion_ms;
        n += 1;
        max_speed = max_speed.max(m.max_speed);
        oversize_max = oversize_max.max(m.oversize);
        if tick(&app) % 100 == 0 {
            println!("{}", metrics_json(&app, s));
        }
    }
    let n = n.max(1) as f64;
    println!(
        "{}",
        json!({
            "summary": true,
            "scenario": name,
            "seed": seed,
            "lod": s.lod,
            "world": s.world.w,
            "ticks": tick(&app),
            "mean_density_ms": sum_d / n,
            "mean_push_ms": sum_p / n,
            "mean_motion_ms": sum_m / n,
            "max_speed": max_speed,
            "oversize_max": oversize_max,
            "nan_fixes": app.world().resource::<PhysicsMetrics>().nan_fixes,
        })
    );
}

/// P8: mean ms per tick of each set, at 1k, 10k and 100k moving bodies (plus the 6 rocks of the random world).
fn bench() {
    let s = Setup { lod: false, world: WorldSize::V0, zoom: 8.0 };
    for &n in BENCH_BODIES.iter() {
        let mut app = app(SEED, s);
        spawn_random(app.world_mut(), WorldSize::V0, n, SEED);
        run_ticks(&mut app, BENCH_WARM, s);
        let (mut sum_d, mut sum_p, mut sum_m, mut k) = (0.0f64, 0.0f64, 0.0f64, 0u64);
        let target = tick(&app) + BENCH_TICKS;
        while tick(&app) < target {
            app.update();
            let m = *app.world().resource::<PhysicsMetrics>();
            sum_d += m.density_ms;
            sum_p += m.push_ms;
            sum_m += m.motion_ms;
            k += 1;
        }
        let k = k.max(1) as f64;
        println!(
            "{}",
            json!({
                "bench": "P8",
                "bodies": n,
                "ticks": BENCH_TICKS,
                "density_ms": sum_d / k,
                "push_ms": sum_p / k,
                "motion_ms": sum_m / k,
                "physics_ms": (sum_d + sum_p + sum_m) / k,
                "oversize": app.world().resource::<PhysicsMetrics>().oversize,
            })
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        bench();
    } else {
        scenario(&args);
    }
}
