//! Headless run: a testkit world (random bodies, grass patches, no physics), then creatures with random
//! colours and two random targets each. One App per range, same seed. Prints JSON lines only, one per range.
//! cargo run -p vision --release --example run -- --creatures 2000 --ranges 10,20,40 --ticks 150

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ColorMask, CorePlugin, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{MapsPlugin, WorldSize};
use vision::{Groups, NearSightedVision, VisionMetrics, VisionPlugin, VisionTarget, VisionTargets};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 7;
const RANDOM_BODIES: u32 = 1000;
const GRASS_PATCHES: u32 = 12;
const TARGETS: usize = 2;

fn parse_args() -> (u32, Vec<u16>, u64) {
    let (mut creatures, mut ranges, mut ticks) = (2000u32, vec![10u16, 20, 40], 150u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--creatures" => creatures = args[i + 1].parse().expect("--creatures takes an integer"),
            "--ranges" => {
                ranges = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().parse().expect("--ranges takes a comma list of integers"))
                    .collect()
            }
            "--ticks" => ticks = args[i + 1].parse().expect("--ticks takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (creatures, ranges, ticks)
}

fn random_colour(rng: &mut SimRng) -> Rgba8 {
    Rgba8::rgb(
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
    )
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

/// Creatures on Ground or Crowd, size 1 to 3, 20 % Both and the rest matching their layer, two random
/// targets each (colour and group drawn at random).
fn spawn_creatures(app: &mut App, ws: WorldSize, n: u32, range: u16) {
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
        app.world_mut().spawn((
            Transform2 { pos, size, layer, rot: 0.0 },
            Render::new(colour),
            NearSightedVision { range, groups },
            targets,
        ));
    }
}

fn run(creatures: u32, range: u16, ticks: u64) -> String {
    let ws = WorldSize::V0;
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: ws, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(VisionPlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_random(app.world_mut(), ws, RANDOM_BODIES, SEED);
    spawn_grass(&mut app, ws);
    spawn_creatures(&mut app, ws, creatures, range);

    let (mut scans, mut texels, mut scan_ms) = (0u64, 0u64, 0f64);
    for _ in 0..ticks {
        let target = app.world().resource::<SimTick>().0 + 1;
        while app.world().resource::<SimTick>().0 < target {
            app.update();
        }
        let m = *app.world().resource::<VisionMetrics>();
        scans += m.scans as u64;
        texels += m.texels;
        scan_ms += m.scan_ms;
    }
    let per_scan = |v: f64| if scans == 0 { 0.0 } else { v / scans as f64 };
    format!(
        "{{\"range\":{range},\"scans\":{scans},\"texels_per_scan\":{:.1},\"us_per_scan\":{:.2},\"ms_per_tick\":{:.4}}}",
        per_scan(texels as f64),
        per_scan(scan_ms * 1000.0),
        scan_ms / ticks as f64,
    )
}

fn main() {
    let (creatures, ranges, ticks) = parse_args();
    for range in ranges {
        println!("{}", run(creatures, range, ticks));
    }
}
