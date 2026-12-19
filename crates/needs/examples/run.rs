//! Headless run: a testkit world of drifting bodies; `--creatures` of them carry advertisers, stats that drift
//! randomly and hand-filled VisionResults (no vision, no physics, no stand-in actions). One JSON line per 10 sim s.
//! --long <cells> gives every creature a long-range result (random hits out to that range, in cells); the near
//! result is random as before. --lod turns the level textures on, --world N makes an N x N world, --zoom sets the
//! camera's px per cell (the vision here is a stand-in, so they only change the maps under it).
//! cargo run -p needs --release --example run -- --creatures 2000 --seconds 60 [--long 100] [--lod --world 1024 --zoom 6]

use std::collections::BTreeMap;
use std::time::Duration;

use lod::{lod_camera_system, LodSettings, Viewport};
use bevy_app::{App, FixedFirst, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Resource, With, World};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    count_tick, Vec2, ActionId, ColorRange, Curve, CorePlugin, Decision, HueSpan, IVec2, LayerGroup, LongVisionResult, SimRng, SimTick, TickSet,
    VisionHit, VisionResult, TICK_HZ,
};
use maps::testkit::{drift_system, spawn_random, Velocity};
use maps::{MapsPlugin, WorldSize};
use needs::{Advertiser, Advertisers, LookFor, NeedCurves, NeedsMetrics, NeedsPlugin, NeedsSet};
use stats::{StatKind, Stats};
use vision::VisionTargets;

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 7;
const PRINT_EVERY_S: u64 = 10;

const EAT: ActionId = ActionId(1);
const SOCIALIZE: ActionId = ActionId(2);
const REST: ActionId = ActionId(3);
const SLEEP: ActionId = ActionId(4);
const TOILET: ActionId = ActionId(5);

struct Args {
    creatures: u32,
    seconds: u64,
    /// Long-range vision out to this many cells; 0: no long-range results.
    long: u16,
    lod: bool,
    world: WorldSize,
    zoom: f32,
}

fn parse_args() -> Args {
    let mut a = Args { creatures: 2000, seconds: 60, long: 0, lod: false, world: WorldSize::V0, zoom: 8.0 };
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--lod" {
            a.lod = true;
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--creatures" => a.creatures = args[i + 1].parse().expect("--creatures takes an integer"),
            "--seconds" => a.seconds = args[i + 1].parse().expect("--seconds takes an integer"),
            "--long" => a.long = args[i + 1].parse().expect("--long takes a number of cells"),
            "--world" => {
                let n: u32 = args[i + 1].parse().expect("--world takes an integer");
                a.world = WorldSize { w: n, h: n };
            }
            "--zoom" => a.zoom = args[i + 1].parse().expect("--zoom takes a number"),
            _ => {}
        }
        i += 2;
    }
    a
}

/// The camera on a fixed path: a loop around the middle of the world.
fn camera_system(tick: Res<SimTick>, ws: Res<WorldSize>, mut vp: ResMut<Viewport>) {
    let t = tick.0 as f32 / (30.0 * TICK_HZ as f32);
    vp.centre = Vec2::new(ws.w as f32 / 10.0 * (0.5 + 0.35 * t.sin()), ws.h as f32 / 10.0 * (0.5 + 0.35 * (0.7 * t).cos()));
}

/// The long-range range in cells (a resource, so the stand-in system knows it).
#[derive(Resource)]
struct LongCells(u16);

/// Random number generator for the fake vision (a resource so the system stays sequential).
#[derive(Resource)]
struct Rng(SimRng);

/// Falling stats: square; Toilet: rising.
fn curves() -> NeedCurves {
    let rising = Curve::new(&[(0.0, 0.0), (25.0, 0.0625), (50.0, 0.25), (75.0, 0.5625), (100.0, 1.0)]).expect("curve");
    NeedCurves([
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        rising,
    ])
}

fn hue(min: u16, max: u16) -> ColorRange {
    ColorRange { hue: Some(HueSpan { min, max }), val_min: 40, val_max: 255, include_grey: false }
}

/// Five advertisers, values randomised ±20% per creature: Eat, Socialize, Rest (colour), Sleep, Toilet (self).
fn advertisers(rng: &mut SimRng) -> Advertisers {
    let mut j = |v: f32| v * rng.range_f32(0.8, 1.2);
    let look = |color, group| Some(LookFor { color, group });
    let list = [
        Advertiser {
            look_for: look(hue(400, 620), LayerGroup::Lower),
            action: EAT,
            deltas: [(StatKind::Satiety, j(40.0)), (StatKind::Toilet, j(5.0))].into_iter().collect(),
            atten: 10.0,
            full_count: 12,
            force_at: None,
        },
        Advertiser {
            look_for: look(hue(900, 1100), LayerGroup::Lower),
            action: SOCIALIZE,
            deltas: [(StatKind::Social, j(40.0))].into_iter().collect(),
            atten: 10.0,
            full_count: 12,
            force_at: None,
        },
        Advertiser {
            look_for: look(hue(60, 200), LayerGroup::Lower),
            action: REST,
            deltas: [(StatKind::Energy, j(50.0))].into_iter().collect(),
            atten: 10.0,
            full_count: 12,
            force_at: None,
        },
        Advertiser {
            look_for: None,
            action: SLEEP,
            deltas: [(StatKind::Energy, j(60.0))].into_iter().collect(),
            atten: 0.0,
            full_count: 0,
            force_at: Some(0.9),
        },
        Advertiser {
            look_for: None,
            action: TOILET,
            deltas: [(StatKind::Toilet, -100.0)].into_iter().collect(),
            atten: 0.0,
            full_count: 0,
            force_at: Some(0.95),
        },
    ];
    Advertisers(list.into_iter().collect())
}

/// Stands in for vision: each creature's VisionResult gets one random hit per registered target, each tick.
fn fake_vision_system(mut rng: ResMut<Rng>, tick: Res<SimTick>, mut q: Query<(&VisionTargets, &mut VisionResult)>) {
    for (targets, mut seen) in &mut q {
        seen.hits.clear();
        for _ in 0..targets.0.len() {
            let count = rng.0.range_u32(0, 40);
            let hit = if count > 0 {
                VisionHit { count: count as f32, nearest: Some(IVec2::new(0, 0)), dist: rng.0.range_f32(0.5, 5.0), lod: ln_core::Lod::L3 }
            } else {
                VisionHit { count: 0.0, nearest: None, dist: f32::INFINITY, lod: ln_core::Lod::L3 }
            };
            seen.hits.push(hit);
        }
        seen.tick = tick.0;
    }
}

/// Stands in for the long-range scan: each creature with a LongVisionResult gets one random hit per target, out to the
/// --long range (about half the time none, the colour unseen). Hits carry no position beyond the distance.
fn fake_long_system(mut rng: ResMut<Rng>, cells: Res<LongCells>, tick: Res<SimTick>, mut q: Query<(&VisionTargets, &mut LongVisionResult)>) {
    let max_m = cells.0 as f32 / 10.0;
    for (targets, mut long) in &mut q {
        long.hits.clear();
        for _ in 0..targets.0.len() {
            let hit = if rng.0.range_u32(0, 2) == 1 {
                VisionHit { count: rng.0.range_u32(1, 40) as f32, nearest: Some(IVec2::new(0, 0)), dist: rng.0.range_f32(0.5, max_m.max(0.6)), lod: ln_core::Lod::L0 }
            } else {
                VisionHit { count: 0.0, nearest: None, dist: f32::INFINITY, lod: ln_core::Lod::L0 }
            };
            long.hits.push(hit);
        }
        long.tick = tick.0;
    }
}

/// Random walk on every stat, with a slight pull of Satiety down, so the creatures keep getting hungry.
fn stat_drift_system(mut rng: ResMut<Rng>, mut q: Query<&mut Stats, With<Advertisers>>) {
    for mut s in &mut q {
        for k in 0..7 {
            let step = rng.0.range_f32(-2.0, 2.0) + if k == 0 { -0.2 } else { 0.0 };
            s.0[k] = (s.0[k] + step).clamp(0.0, 100.0);
        }
    }
}

fn give_needs(world: &mut World, n: u32, seed: u64, long: bool) {
    let mut rng = SimRng::from_seed(seed ^ 0x4EED);
    let ids: Vec<Entity> = world.query_filtered::<Entity, With<Velocity>>().iter(world).take(n as usize).collect();
    for e in ids {
        let stats = Stats([
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
        ]);
        let ads = advertisers(&mut rng);
        world.entity_mut(e).insert((stats, curves(), ads, VisionResult::default()));
        if long {
            world.entity_mut(e).insert(LongVisionResult::default());
        }
    }
}

/// Decisions per action id, counted over every creature that has one.
fn by_action(world: &mut World) -> BTreeMap<u16, u64> {
    let mut counts = BTreeMap::new();
    for d in world.query::<&Decision>().iter(world) {
        *counts.entry(d.action.0).or_insert(0) += 1;
    }
    counts
}

fn run(a: Args) {
    let (creatures, seconds) = (a.creatures, a.seconds);
    let ws = a.world;
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: ws, comfort_every: 15, comfort_offset: 0, lod: LodSettings { enabled: a.lod, ..LodSettings::default() }, ..MapsPlugin::default() })
        .insert_resource(Viewport { centre: Vec2::ZERO, size_m: Vec2::ZERO, zoom: a.zoom })
        .add_systems(FixedFirst, camera_system.after(count_tick).before(lod_camera_system))
        .add_plugins(NeedsPlugin)
        .insert_resource(Rng(SimRng::from_seed(SEED ^ 0xBEEF)))
        .insert_resource(LongCells(a.long))
        .add_systems(FixedUpdate, fake_long_system.in_set(TickSet::Behaviour).before(NeedsSet::Attach))
        .add_systems(FixedUpdate, drift_system.in_set(TickSet::Physics))
        .add_systems(FixedUpdate, fake_vision_system.in_set(TickSet::Behaviour).before(NeedsSet::Attach))
        .add_systems(FixedUpdate, stat_drift_system.in_set(TickSet::Post))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_random(app.world_mut(), ws, creatures, SEED);
    give_needs(app.world_mut(), creatures, SEED, a.long > 0);

    let window = PRINT_EVERY_S * TICK_HZ as u64;
    let total = seconds * TICK_HZ as u64;
    let (mut scored, mut interrupts, mut forced, mut long) = (0u64, 0u64, 0u64, 0u64);
    let mut ms = 0f64;
    for k in 1..=total {
        app.update();
        let m = *app.world().resource::<NeedsMetrics>();
        scored += m.scored as u64;
        interrupts += m.interrupts as u64;
        forced += m.forced as u64;
        long += m.long as u64;
        ms += m.ms;
        if k % window == 0 {
            let t = k / TICK_HZ as u64;
            let us_per = if scored == 0 { 0.0 } else { ms * 1000.0 / scored as f64 };
            let actions: Vec<String> = by_action(app.world_mut()).iter().map(|(a, n)| format!("\"{a}\":{n}")).collect();
            println!(
                "{{\"t\":{t},\"scored\":{scored},\"by_action\":{{{}}},\"interrupts\":{interrupts},\"forced\":{forced},\"long\":{long},\"us_per_creature\":{us_per:.3},\"ms_per_tick\":{:.4}}}",
                actions.join(","),
                ms / window as f64,
            );
            scored = 0;
            interrupts = 0;
            forced = 0;
            long = 0;
            ms = 0.0;
        }
    }
}

fn main() {
    run(parse_args());
}
