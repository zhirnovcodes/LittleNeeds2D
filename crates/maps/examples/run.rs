//! Headless run of the testkit world with host drift. Prints JSON lines only: one every 100 ticks and a summary.
//! cargo run -p maps --release --features testkit --example run -- --entities 2000 --seed 7 --ticks 300

use std::time::{Duration, Instant};

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{every_ticks, CorePlugin, SimTick, TickSet, Transform2};
use maps::testkit::{drift_system, spawn_random};
use maps::{MapsMetrics, MapsPlugin, MapsSet, PositionHash, WorldSize};
use serde_json::json;

const TICK_NS: u64 = 33_333_334;
const COMFORT_EVERY: u64 = 15;
const REPORT_EVERY: u64 = 100;

/// Wall-clock stamps around the three fill passes: 0 hash, 1 colour, 2 comfort.
#[derive(Resource, Default)]
struct Stamps {
    start: [Option<Instant>; 3],
    total_ms: [f64; 3],
    runs: [u64; 3],
}

fn begin<const K: usize>(mut s: ResMut<Stamps>) {
    s.start[K] = Some(Instant::now());
}

fn end<const K: usize>(mut s: ResMut<Stamps>) {
    if let Some(t) = s.start[K].take() {
        s.total_ms[K] += t.elapsed().as_secs_f64() * 1000.0;
        s.runs[K] += 1;
    }
}

fn parse_args() -> (u32, u64, u64) {
    let (mut entities, mut seed, mut ticks) = (2000u32, 7u64, 300u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--entities" => entities = args[i + 1].parse().expect("--entities takes an integer"),
            "--seed" => seed = args[i + 1].parse().expect("--seed takes an integer"),
            "--ticks" => ticks = args[i + 1].parse().expect("--ticks takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (entities, seed, ticks)
}

fn main() {
    let (n, seed, ticks) = parse_args();
    let ws = WorldSize::V0;
    let due = every_ticks(COMFORT_EVERY, 0);

    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: COMFORT_EVERY as u32,
            comfort_offset: 0,
        })
        .init_resource::<Stamps>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)))
        .add_systems(
            FixedUpdate,
            (
                drift_system.in_set(TickSet::Physics).after(MapsSet::Hash),
                begin::<0>.before(MapsSet::Hash),
                end::<0>.after(MapsSet::Hash),
                begin::<1>.after(TickSet::Physics).before(MapsSet::Color),
                end::<1>.after(MapsSet::Color),
                begin::<2>.after(MapsSet::Color).before(MapsSet::Comfort).run_if(due.clone()),
                end::<2>.after(MapsSet::Comfort).run_if(due),
            ),
        );
    spawn_random(app.world_mut(), ws, n, seed);
    let count = app.world_mut().query::<&Transform2>().iter(app.world()).count();

    let mut last_tick = 0u64;
    let mut last_total = [0.0f64; 3];
    let mut last_runs = [0u64; 3];
    let mut lines = Vec::new();
    while app.world().resource::<SimTick>().0 < ticks {
        app.update();
        let tick = app.world().resource::<SimTick>().0;
        if tick % REPORT_EVERY == 0 && tick > last_tick {
            let stamps = app.world().resource::<Stamps>();
            let total = stamps.total_ms;
            let runs = stamps.runs;
            let span = (tick - last_tick) as f64;
            let comfort_runs = (runs[2] - last_runs[2]).max(1) as f64;
            let metrics = app.world().resource::<MapsMetrics>();
            lines.push(json!({
                "tick": tick,
                "entities": count,
                "hash_ms": (total[0] - last_total[0]) / span,
                "color_ms": (total[1] - last_total[1]) / span,
                "comfort_ms": (total[2] - last_total[2]) / comfort_runs,
                "oversize_color": metrics.oversize_color,
                "oversize_comfort": metrics.oversize_comfort,
            }));
            last_tick = tick;
            last_total = total;
            last_runs = runs;
        }
    }

    let ticks_done = app.world().resource::<SimTick>().0 as f64;
    let stamps = app.world().resource::<Stamps>();
    let metrics = app.world().resource::<MapsMetrics>().clone();
    let hashed = app.world().resource::<PositionHash>();
    let summary = json!({
        "final": true,
        "ticks": ticks_done as u64,
        "entities": count,
        "statics": metrics.statics,
        "hashed": [hashed.layers[0].len(), hashed.layers[1].len()],
        "mean_hash_ms": stamps.total_ms[0] / ticks_done,
        "mean_color_ms": stamps.total_ms[1] / ticks_done,
        "mean_comfort_ms": stamps.total_ms[2] / stamps.runs[2].max(1) as f64,
    });

    for line in lines {
        println!("{line}");
    }
    println!("{summary}");
}
