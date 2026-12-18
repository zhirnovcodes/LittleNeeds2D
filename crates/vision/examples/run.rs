//! Headless run: a testkit world (random bodies, grass patches, no physics), then creatures with random
//! colours and two random targets each. One App per range, same seed. Prints JSON lines only, one per range.
//!   cargo run -p vision --release --example run -- --creatures 2000 --ranges 10,20,40 --ticks 150
//!   cargo run -p vision --release --example run -- --creatures 2000 --ranges 10,20,40 --ticks 150 --lod --world 1024 --zoom 6
//! With --lod the camera moves along a fixed diagonal, each creature also has long-range vision (range x 5 cells), and
//! the JSON adds texels_per_level and long_scans / long_texels.

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, Viewport};
use ln_core::{ColorMask, CorePlugin, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{MapsPlugin, WorldSize};
use vision::{Groups, LongRangeVision, NearSightedVision, VisionMetrics, VisionPlugin, VisionTarget, VisionTargets};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 7;
const RANDOM_BODIES: u32 = 1000;
const GRASS_PATCHES: u32 = 12;
const TARGETS: usize = 2;
/// Ticks per camera step along the fixed path.
const CAMERA_STEP: u64 = 30;

struct Args {
    creatures: u32,
    ranges: Vec<u16>,
    ticks: u64,
    lod: bool,
    world: u32,
    zoom: f32,
}

fn parse_args() -> Args {
    let mut a = Args { creatures: 2000, ranges: vec![10, 20, 40], ticks: 150, lod: false, world: 0, zoom: 8.0 };
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--creatures" => a.creatures = args[i + 1].parse().expect("--creatures takes an integer"),
            "--ranges" => {
                a.ranges = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().parse().expect("--ranges takes a comma list of integers"))
                    .collect()
            }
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

fn random_colour(rng: &mut SimRng) -> Rgba8 {
    Rgba8::rgb(
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
    )
}

/// The camera at fraction f of the fixed diagonal, in metres.
fn camera(ws: WorldSize, step: u64, of: u64) -> Vec2 {
    let f = if of <= 1 { 0.0 } else { step as f32 / (of - 1) as f32 };
    let fx = 0.2 + 0.6 * f;
    Vec2::new(ws.w as f32 * fx / 10.0, ws.h as f32 * fx / 10.0)
}

/// Grass patches of 10 to 30 texels: LowerGrass and HigherGrass alternate.
fn spawn_grass(app: &mut App, ws: WorldSize) {
    let mut rng = SimRng::from_seed(SEED ^ 0x6A55);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for i in 0..GRASS_PATCHES {
        let (layer, colour) = if i % 2 == 0 {
            (Layer::LowerGrass, Rgba8::rgb(60, 170, 60))
        } else {
            (Layer::HigherGrass, Rgba8::rgb(40, 200, 40))
        };
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let size = rng.range_f32(10.0, 30.0);
        app.world_mut().spawn((Transform2 { pos, size, layer, rot: 0.0 }, Render::new(colour)));
    }
}

/// Creatures on Ground or Crowd, size 1 to 3, 20 % Both and the rest matching their layer, two random targets each
/// (colour and group drawn at random). With lod, each also has long-range vision.
fn spawn_creatures(app: &mut App, ws: WorldSize, n: u32, range: u16, lod: bool) {
    let mut rng = SimRng::from_seed(SEED);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for _ in 0..n {
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let groups = if rng.next_f32() < 0.2 {
            Groups::Both
        } else if layer.group() == LayerGroup::Lower {
            Groups::Lower
        } else {
            Groups::Higher
        };
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let size = rng.range_f32(1.0, 3.0);
        let colour = random_colour(&mut rng);
        let mut targets = VisionTargets::default();
        for _ in 0..TARGETS {
            let group = if rng.next_f32() < 0.5 { LayerGroup::Lower } else { LayerGroup::Higher };
            let mask = ColorMask::of(random_colour(&mut rng));
            targets.0.push(VisionTarget { mask, group });
        }
        let body = (Transform2 { pos, size, layer, rot: 0.0 }, Render::new(colour), NearSightedVision { range, groups }, targets.clone());
        let e = app.world_mut().spawn(body).id();
        if lod {
            app.world_mut().entity_mut(e).insert(LongRangeVision { range: range * 5, groups, refine_k: 4 });
        }
    }
}

fn run(a: &Args, range: u16) -> String {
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
        .add_plugins(VisionPlugin)
        .insert_resource(Viewport { centre: camera(ws, 0, 1), size_m: Vec2::ZERO, zoom: a.zoom })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_random(app.world_mut(), ws, RANDOM_BODIES, SEED);
    spawn_grass(&mut app, ws);
    spawn_creatures(&mut app, ws, a.creatures, range, a.lod);
    let of = (a.ticks / CAMERA_STEP).max(2);

    let (mut scans, mut texels, mut scan_ms) = (0u64, 0u64, 0f64);
    let mut per_level = [0u64; 4];
    let (mut long_scans, mut long_texels) = (0u64, 0u64);
    for _ in 0..a.ticks {
        let target = app.world().resource::<SimTick>().0 + 1;
        while app.world().resource::<SimTick>().0 < target {
            if a.lod {
                let step = app.world().resource::<SimTick>().0 / CAMERA_STEP;
                app.insert_resource(Viewport { centre: camera(ws, step.min(of - 1), of), size_m: Vec2::ZERO, zoom: a.zoom });
            }
            app.update();
        }
        let m = *app.world().resource::<VisionMetrics>();
        scans += m.scans as u64;
        texels += m.texels;
        scan_ms += m.scan_ms;
        for k in 0..4 {
            per_level[k] += m.texels_per_level[k];
        }
        long_scans += m.long_scans as u64;
        long_texels += m.long_texels;
    }
    let per_scan = |v: f64| if scans == 0 { 0.0 } else { v / scans as f64 };
    let mut line = serde_json::json!({
        "range": range,
        "lod": a.lod,
        "world": ws.w,
        "scans": scans,
        "texels_per_scan": per_scan(texels as f64),
        "us_per_scan": per_scan(scan_ms * 1000.0),
        "ms_per_tick": scan_ms / a.ticks as f64,
    });
    if a.lod {
        line["texels_per_level"] = serde_json::json!(per_level);
        line["long_scans"] = serde_json::json!(long_scans);
        line["long_texels"] = serde_json::json!(long_texels);
    }
    line.to_string()
}

fn main() {
    let a = parse_args();
    for &range in a.ranges.clone().iter() {
        println!("{}", run(&a, range));
    }
}
