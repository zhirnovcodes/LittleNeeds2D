//! Headless run of the testkit world with host drift. Prints JSON lines only: one every 100 ticks and a summary.
//! cargo run -p maps --release --features testkit --example run -- --entities 2000 --seed 7 --ticks 300 [--lod --world 1024 --zoom 6]
//! With --lod the camera moves along a fixed path and the lines add bytes_per_level, raster_chunks, static_overflow and
//! grass_texels.

use std::time::{Duration, Instant};

use bevy_app::{App, FixedFirst, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{count_tick, every_ticks, CorePlugin, SimTick, TickSet, Transform2, Vec2};
use lod::{lod_camera_system, LodSettings, Viewport};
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

/// Options: entities, seed, ticks, lod (flag), world (square side in texels), zoom (px per cell).
struct Args {
    entities: u32,
    seed: u64,
    ticks: u64,
    lod: bool,
    world: u32,
    zoom: f32,
}

fn parse_args() -> Args {
    let mut a = Args { entities: 2000, seed: 7, ticks: 300, lod: false, world: 256, zoom: 6.0 };
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        let next = args.get(i + 1);
        match args[i].as_str() {
            "--lod" => {
                a.lod = true;
                i += 1;
                continue;
            }
            "--entities" => a.entities = next.and_then(|v| v.parse().ok()).expect("--entities takes an integer"),
            "--seed" => a.seed = next.and_then(|v| v.parse().ok()).expect("--seed takes an integer"),
            "--ticks" => a.ticks = next.and_then(|v| v.parse().ok()).expect("--ticks takes an integer"),
            "--world" => a.world = next.and_then(|v| v.parse().ok()).expect("--world takes an integer"),
            "--zoom" => a.zoom = next.and_then(|v| v.parse().ok()).expect("--zoom takes a number"),
            _ => {}
        }
        i += 2;
    }
    a
}

/// The camera path (LOD runs only): a slow loop over the map, zoom fixed.
fn camera_system(tick: Res<SimTick>, ws: Res<WorldSize>, mut vp: ResMut<Viewport>) {
    let t = tick.0 as f32 / 60.0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    vp.centre = Vec2::new(wm * (0.5 + 0.35 * t.sin()), hm * (0.5 + 0.35 * (0.7 * t).cos()));
}

fn main() {
    let a = parse_args();
    let ws = WorldSize { w: a.world, h: a.world };
    let due = every_ticks(COMFORT_EVERY, 0);
    let lod = LodSettings { enabled: a.lod, ..LodSettings::default() };

    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: a.seed })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: COMFORT_EVERY as u32,
            comfort_offset: 0,
            lod,
            ..MapsPlugin::default()
        })
        .init_resource::<Stamps>()
        .insert_resource(Viewport { centre: Vec2::ZERO, size_m: Vec2::ZERO, zoom: a.zoom })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)))
        .add_systems(FixedFirst, camera_system.after(count_tick).before(lod_camera_system))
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
    spawn_random(app.world_mut(), ws, a.entities, a.seed);
    let count = app.world_mut().query::<&Transform2>().iter(app.world()).count();

    let mut last_tick = 0u64;
    let mut last_total = [0.0f64; 3];
    let mut last_runs = [0u64; 3];
    let mut lines = Vec::new();
    while app.world().resource::<SimTick>().0 < a.ticks {
        app.update();
        let tick = app.world().resource::<SimTick>().0;
        if tick % REPORT_EVERY == 0 && tick > last_tick {
            let stamps = app.world().resource::<Stamps>();
            let total = stamps.total_ms;
            let runs = stamps.runs;
            let span = (tick - last_tick) as f64;
            let comfort_runs = (runs[2] - last_runs[2]).max(1) as f64;
            let metrics = app.world().resource::<MapsMetrics>();
            let mut line = json!({
                "tick": tick,
                "entities": count,
                "hash_ms": (total[0] - last_total[0]) / span,
                "color_ms": (total[1] - last_total[1]) / span,
                "comfort_ms": (total[2] - last_total[2]) / comfort_runs,
                "oversize_color": metrics.oversize_color,
                "oversize_comfort": metrics.oversize_comfort,
            });
            if a.lod {
                add_lod_fields(&mut line, metrics);
            }
            lines.push(line);
            last_tick = tick;
            last_total = total;
            last_runs = runs;
        }
    }

    let ticks_done = app.world().resource::<SimTick>().0 as f64;
    let stamps = app.world().resource::<Stamps>();
    let metrics = app.world().resource::<MapsMetrics>().clone();
    let hashed = app.world().resource::<PositionHash>();
    let mut summary = json!({
        "final": true,
        "ticks": ticks_done as u64,
        "entities": count,
        "statics": metrics.statics,
        "hashed": [hashed.layers[0].len(), hashed.layers[1].len()],
        "mean_hash_ms": stamps.total_ms[0] / ticks_done,
        "mean_color_ms": stamps.total_ms[1] / ticks_done,
        "mean_comfort_ms": stamps.total_ms[2] / stamps.runs[2].max(1) as f64,
    });
    if a.lod {
        add_lod_fields(&mut summary, &metrics);
    }

    for line in lines {
        println!("{line}");
    }
    println!("{summary}");
}

/// The LOD fields: bytes per level summed over the maps, and the raster and grass counters.
fn add_lod_fields(obj: &mut serde_json::Value, m: &MapsMetrics) {
    let b = &m.bytes;
    let mut per_level = [0usize; 4];
    for k in 0..4 {
        per_level[k] = b.colour[k] + b.comfort[k] + b.comfort_base[k] + b.nutrition[k] + b.density[k] + b.push_out[k];
    }
    obj["bytes_per_level"] = json!(per_level);
    obj["rock_bytes"] = json!(m.rock_bytes);
    obj["rock_cells"] = json!(m.rock_cells);
    obj["raster_chunks"] = json!(m.raster_chunks);
    obj["static_overflow"] = json!(m.static_overflow);
    obj["grass_texels"] = json!(m.grass_texels);
}
