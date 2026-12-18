//! Headless run of N random entities at every speed. Prints one JSON object and nothing else.
//! cargo run -p ln_core --release --example run -- --n 1000 --seed 1 --lag-ms 0

use std::time::{Duration, Instant};

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    bucket_of, every_ticks, ChancePerSec, CorePlugin, Layer, Render, Rgba8, SimRng, SimSpeed, SimStats,
    SimTick, TickSet, Transform2, Vec2, TICK_HZ,
};
use serde_json::{json, Value};

const FRAME_NS: u64 = 16_666_667;
const SIM_SECONDS: f64 = 60.0;

/// Host-only: a chance per sim second for each entity.
#[derive(Component)]
struct HostChance {
    p: f32,
    chance: ChancePerSec,
}

#[derive(Resource, Default)]
struct ChanceStats {
    rolls: u64,
    hits: u64,
}

/// Rolls every entity's chance every 3rd tick, with one generator for the system.
fn roll_chances(q: Query<&HostChance>, mut rng: Local<SimRng>, mut stats: ResMut<ChanceStats>) {
    for c in &q {
        stats.rolls += 1;
        if c.chance.roll(&mut rng) {
            stats.hits += 1;
        }
    }
}

/// Same generator order as the web host: r, g, b, layer, size, pos x, pos y, p.
fn build_app(seed: u64, n: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .init_resource::<ChanceStats>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .add_systems(
            FixedUpdate,
            roll_chances.in_set(TickSet::Behaviour).run_if(every_ticks(3, 0)),
        );

    let mut rng = SimRng::from_seed(seed);
    for _ in 0..n {
        let rgb = Rgba8::rgb(
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
        );
        let layer = Layer::ALL[rng.range_u32(0, 4) as usize];
        let size = rng.range_f32(0.25, 4.5);
        let pos = Vec2::new(rng.range_f32(0.0, 25.6), rng.range_f32(0.0, 16.0));
        let p = rng.range_f32(0.0, 0.5);
        app.world_mut().spawn((
            Transform2 { pos, size, layer, rot: 0.0 },
            Render::new(rgb),
            HostChance {
                p,
                chance: ChancePerSec::new(p, 3),
            },
        ));
    }
    app
}

/// Colour bucket counts and grey share of the entities of one seed.
fn colour_stats(seed: u64, n: u32) -> (Vec<u64>, f64) {
    let mut rng = SimRng::from_seed(seed);
    let mut buckets = vec![0u64; 32];
    let mut grey = 0u64;
    for _ in 0..n {
        let c = Rgba8::rgb(
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
        );
        let b = bucket_of(c);
        buckets[b as usize] += 1;
        if b % 8 == 7 {
            grey += 1;
        }
        // Skip the layer, size, position and p draws of the entity.
        rng.range_u32(0, 4);
        rng.range_f32(0.0, 1.0);
        rng.range_f32(0.0, 1.0);
        rng.range_f32(0.0, 1.0);
        rng.range_f32(0.0, 1.0);
    }
    (buckets, grey as f64 / n.max(1) as f64)
}

/// Chi-square of the top 8 bits of 1M values, and neighbour correlation of derived streams.
fn rng_stats(seed: u64) -> (f64, f64) {
    let mut rng = SimRng::from_seed(seed);
    let mut bins = [0u64; 256];
    for _ in 0..1_000_000 {
        bins[(rng.next_u32() >> 24) as usize] += 1;
    }
    let e = 1_000_000.0 / 256.0;
    let chi: f64 = bins.iter().map(|&o| (o as f64 - e).powi(2) / e).sum();

    let base = SimRng::from_seed(seed).next_u64();
    let a: Vec<f64> = (0..=1_000_000u32)
        .map(|i| SimRng::derive(base, i).next_f32() as f64)
        .collect();
    let (mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 0..1_000_000 {
        let (x, y) = (a[i], a[i + 1]);
        sx += x;
        sy += y;
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    let n = 1_000_000.0;
    let r = (n * sxy - sx * sy) / ((n * sxx - sx * sx) * (n * syy - sy * sy)).sqrt();
    (chi, r)
}

/// Runs 60 sim s at one speed. Returns the run's JSON and the chance report (rolls, mean p, observed p).
fn run_speed(seed: u64, n: u32, speed: SimSpeed, lag_ms: u64) -> (Value, Value) {
    let mut app = build_app(seed, n);
    // Warm-up with zero real time applies the speed.
    app.insert_resource(speed);
    app.update();

    let frame = Duration::from_nanos(FRAME_NS) + Duration::from_millis(lag_ms);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(frame));
    let frames = (SIM_SECONDS / speed.factor() * 60.0).round() as u64;

    let start = Instant::now();
    let t0 = app.world().resource::<SimTick>().0;
    let mut max_per_frame = 0u32;
    for _ in 0..frames {
        app.update();
        max_per_frame = max_per_frame.max(app.world().resource::<SimStats>().ticks_last_frame);
    }
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    let ticks = app.world().resource::<SimTick>().0 - t0;
    let ideal = (SIM_SECONDS * TICK_HZ) as u64;
    let real_secs = frames as f64 * frame.as_secs_f64();
    let run = json!({
        "speed": speed.factor(),
        "frames": frames,
        "ticks": ticks,
        "sim_seconds": ticks as f64 / TICK_HZ,
        "max_ticks_per_frame": max_per_frame,
        "dropped_ticks": ideal.saturating_sub(ticks),
        "achieved_speed": ticks as f64 / TICK_HZ / real_secs,
        "elapsed_ms": elapsed_ms,
    });

    let stats = app.world().resource::<ChanceStats>();
    let (rolls, hits) = (stats.rolls, stats.hits);
    let mut q = app.world_mut().query::<&HostChance>();
    let (sum_p, count) = q.iter(app.world()).fold((0.0f64, 0u64), |(s, c), h| (s + h.p as f64, c + 1));
    // A roll every 3rd tick is 10 rolls per sim second.
    let chance = json!({
        "rolls": rolls,
        "mean_p": sum_p / count.max(1) as f64,
        "observed_p": 1.0 - (1.0 - hits as f64 / rolls.max(1) as f64).powf(10.0),
    });
    (run, chance)
}

fn parse_args() -> (u64, u32, u64) {
    let (mut seed, mut n, mut lag_ms) = (1u64, 1000u32, 0u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--seed" => seed = args[i + 1].parse().expect("--seed takes an integer"),
            "--n" => n = args[i + 1].parse().expect("--n takes an integer"),
            "--lag-ms" => lag_ms = args[i + 1].parse().expect("--lag-ms takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (seed, n, lag_ms)
}

fn main() {
    let (seed, n, lag_ms) = parse_args();
    let start = Instant::now();
    let (buckets, grey_share) = colour_stats(seed, n);
    let (chi, neighbour_r) = rng_stats(seed);

    let mut runs = Vec::new();
    let mut chance = Value::Null;
    for speed in SimSpeed::ALL {
        let (run, c) = run_speed(seed, n, speed, lag_ms);
        runs.push(run);
        if speed == SimSpeed::X1 {
            chance = c;
        }
    }

    let out = json!({
        "crate": "ln_core",
        "entities": n,
        "seed": seed,
        "frame_ns": FRAME_NS,
        "lag_ms": lag_ms,
        "runs": runs,
        "buckets": buckets,
        "grey_share": grey_share,
        "chance": chance,
        "rng": { "chi_square_256": chi, "neighbour_r": neighbour_r },
        "elapsed_ms": start.elapsed().as_secs_f64() * 1000.0,
    });
    println!("{}", serde_json::to_string_pretty(&out).expect("json"));
}
