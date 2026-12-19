//! Headless run: a testkit-free world of creatures and food that receive random orders, as on the Actions
//! tab. Stand-ins play the sim's part: a corpse for each death, a poop for each SpawnRequest.
//! JSON lines only, one per 10 sim s.
//! With --lod the world has the level textures (the camera on a fixed path around the middle of the world);
//! --world N makes an N x N world (default 256 x 160), --zoom sets the camera's px per cell.
//! cargo run -p actions --release --example run -- --creatures 2000 --seconds 60 [--lod] [--world 1024] [--zoom 6]

use std::time::Duration;

use actions::bite::SpawnRequest;
use actions::chain::{ActionChain, Order, Target};
use actions::ids::{ATTACK, EAT, FLEE, REST, SOCIALIZE, TOILET};
use ln_core::ActionId;
use actions::{ActionRates, ActionSet, ActionsMetrics, ActionsPlugin};
use bevy_app::{App, FixedFirst, FixedUpdate};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With, Without, World};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{count_tick, ColorMask, CorePlugin, Curve, Layer, Render, Rgba8, SimRng, SimTick, TickSet, Transform2, Vec2, DT, TICK_HZ};
use lod::{lod_camera_system, LodSettings, Viewport};
use maps::{MapStatic, MapsPlugin, Edible, WorldSize};
use pathfinding::PathfindingPlugin;
use physics::scenario::spawn_body;
use physics::PhysicsPlugin;
use stats::{Bio, Died, Dead, StatRates, Stats, StatsPlugin, StatsSet};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 9;
const PRINT_EVERY_S: u64 = 10;
const DEFAULT_WORLD: (u32, u32) = (256, 160);
/// Orders per creature: a random action is pushed while the queue holds fewer than this.
const QUEUE_BELOW: usize = 2;
/// Food dots per sim second, and their nutrition.
const FOOD_RATE: f32 = 1.0;
const FOOD_NUTRITION: f32 = 30.0;
const CORPSE_NUTRITION: f32 = 40.0;
const POOP_NUTRITION: f32 = 5.0;

struct Args {
    creatures: u32,
    seconds: u64,
    lod: bool,
    world: WorldSize,
    zoom: f32,
}

fn parse_args() -> Args {
    let mut a = Args { creatures: 2000, seconds: 60, lod: false, world: WorldSize { w: DEFAULT_WORLD.0, h: DEFAULT_WORLD.1 }, zoom: 8.0 };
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

/// The camera on a fixed path: a loop of 30 sim s around the middle of the world, at --zoom.
fn camera_system(tick: Res<SimTick>, ws: Res<WorldSize>, zoom: Res<Zoom>, mut vp: ResMut<Viewport>) {
    let t = tick.0 as f32 / (30.0 * TICK_HZ as f32);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    vp.centre = Vec2::new(wm * (0.5 + 0.35 * t.sin()), hm * (0.5 + 0.35 * (0.7 * t).cos()));
    vp.zoom = zoom.0;
}

#[derive(Resource)]
struct Zoom(f32);

/// Marks a log: a MapStatic that REST orders go to.
#[derive(Component)]
struct Log;

/// Positions of the moving creatures, food and logs, rebuilt each tick for the random orders.
#[derive(Resource, Default)]
struct Snap {
    creatures: Vec<(Vec2, Layer, ColorMask)>,
    food: Vec<Vec2>,
    logs: Vec<Vec2>,
}

#[derive(Resource, Default)]
struct FoodClock(f32);

fn snapshot_system(
    mut snap: ResMut<Snap>,
    creatures: Query<(&Transform2, &Render), With<ActionRates>>,
    food: Query<(&Transform2, &Edible)>,
    logs: Query<&Transform2, With<Log>>,
) {
    snap.creatures.clear();
    snap.creatures.extend(creatures.iter().map(|(t, r)| (t.pos, t.layer, r.mask())));
    snap.food.clear();
    snap.food.extend(food.iter().map(|(t, _)| t.pos));
    snap.logs.clear();
    snap.logs.extend(logs.iter().map(|t| t.pos));
}

/// Keeps food coming: FOOD_RATE dots per sim second on random ground.
fn food_system(mut commands: Commands, mut clock: ResMut<FoodClock>, mut rng: Local<SimRng>, ws: Res<WorldSize>) {
    clock.0 += FOOD_RATE * DT;
    while clock.0 >= 1.0 {
        clock.0 -= 1.0;
        let pos = Vec2::new(rng.range_f32(0.0, ws.w as f32 / 10.0), rng.range_f32(0.0, ws.h as f32 / 10.0));
        commands.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: FOOD_NUTRITION }));
    }
}

/// Stand-in orders: while the queue is short, a random action with a target that fits it.
fn orders_system(
    snap: Res<Snap>,
    mut rng: Local<Option<SimRng>>,
    mut q: Query<(&Transform2, &mut ActionChain), Without<Dead>>,
) {
    let rng = rng.get_or_insert_with(|| SimRng::from_seed(SEED ^ 0x0D));
    let n = snap.creatures.len();
    for (t, mut chain) in &mut q {
        if chain.queue.len() >= QUEUE_BELOW || chain.pending.is_some() {
            continue;
        }
        let r = rng.next_f32();
        let pick = |v: &[Vec2], rng: &mut SimRng| -> Option<Vec2> {
            if v.is_empty() {
                None
            } else {
                Some(v[rng.range_u32(0, v.len() as u32) as usize])
            }
        };
        // Creatures within 10 m: a random one from the snapshot (a few tries).
        let near = |rng: &mut SimRng| -> Option<(Vec2, Layer, ColorMask)> {
            for _ in 0..8 {
                if n == 0 {
                    break;
                }
                let p = snap.creatures[rng.range_u32(0, n as u32) as usize];
                if p.0 != t.pos && p.0.distance(t.pos) <= 10.0 {
                    return Some(p);
                }
            }
            None
        };
        let order: Option<Order> = if r < 0.35 {
            pick(&snap.food, rng).map(|p| Order { action: EAT, target: Some(Target { pos: p, layer: Layer::Ground, mask: ColorMask::EMPTY }) })
        } else if r < 0.65 {
            Some(Order { action: ActionId::WANDER, target: None })
        } else if r < 0.70 {
            near(rng).map(|(pos, layer, mask)| Order { action: ATTACK, target: Some(Target { pos, layer, mask }) })
        } else if r < 0.80 {
            near(rng).map(|(pos, layer, mask)| Order { action: FLEE, target: Some(Target { pos, layer, mask }) })
        } else if r < 0.85 {
            pick(&snap.logs, rng).map(|p| Order { action: REST, target: Some(Target { pos: p, layer: Layer::Ground, mask: ColorMask::EMPTY }) })
        } else if r < 0.95 {
            near(rng).map(|(pos, layer, mask)| Order { action: SOCIALIZE, target: Some(Target { pos, layer, mask }) })
        } else {
            Some(Order { action: TOILET, target: None })
        };
        if let Some(o) = order {
            chain.push(o);
        }
    }
}

/// Stand-in sim: each death leaves a corpse (food) where it fell, and the creature is removed.
fn corpse_system(mut commands: Commands, mut died: MessageReader<Died>) {
    for d in died.read() {
        commands.spawn((Transform2 { pos: d.pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: CORPSE_NUTRITION }));
        commands.entity(d.entity).despawn();
    }
}

/// Stand-in sim: a poop is food where the SpawnRequest said.
fn poop_system(mut commands: Commands, mut spawns: MessageReader<SpawnRequest>) {
    for s in spawns.read() {
        commands.spawn((Transform2 { pos: s.pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: POOP_NUTRITION }));
    }
}

/// Creature rates: a random ±20% spread around the defaults; bites are 1 texel (minnow) or 3 (pike).
fn action_rates(rng: &mut SimRng) -> ActionRates {
    let d = ActionRates::default();
    let mut spread = |v: f32| v * rng.range_f32(0.8, 1.2);
    ActionRates {
        walk_frac: spread(d.walk_frac),
        satiety_move: spread(d.satiety_move),
        energy_move: spread(d.energy_move),
        idle_satiety: spread(d.idle_satiety),
        idle_energy: spread(d.idle_energy),
        sleep_satiety: spread(d.sleep_satiety),
        bite_energy: spread(d.bite_energy),
        bite_toilet: spread(d.bite_toilet),
        poop_energy: spread(d.poop_energy),
        sleep_gain: spread(d.sleep_gain),
        social_gain: spread(d.social_gain),
        bite_power: spread(d.bite_power),
        bite_size: if spread(1.0) < 1.0 { 1 } else { 3 },
        bite_interval: spread(d.bite_interval),
        spray_social: d.spray_social,
        spray_every: d.spray_every,
    }
}

fn stat_rates() -> StatRates {
    StatRates {
        safety_recover: 3.0,
        social_decay: 0.1,
        toilet_fill: 1.0,
        toilet_per_bite: 5.0,
        health_regen: 0.2,
        starve_below: 0.0,
        starve_curve: Curve::linear(),
        lonely_below: 0.0,
        lonely_health_loss: 0.0,
    }
}

fn spawn_world(world: &mut World, n: u32, seed: u64, ws: WorldSize) {
    let (world_w_m, world_h_m) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let mut rng = SimRng::from_seed(seed);
    for _ in 0..n {
        let colour = Rgba8::rgb(
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
        );
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let pos = Vec2::new(rng.range_f32(0.5, world_w_m - 0.5), rng.range_f32(0.5, world_h_m - 0.5));
        let size = rng.range_f32(1.0, 3.0);
        let e = spawn_body(world, pos, size, layer, 1.0, 1.0, 2.0, Vec2::ZERO, colour);
        let stats = Stats([
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            100.0,
            100.0,
            50.0,
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
        ]);
        let bio = Bio {
            max_speed: rng.range_f32(0.4, 1.2),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let rates = action_rates(&mut rng);
        world.entity_mut(e).insert((stats, bio, stat_rates(), rates));
    }
    for _ in 0..3 {
        let pos = Vec2::new(rng.range_f32(1.0, world_w_m - 1.0), rng.range_f32(1.0, world_h_m - 1.0));
        world.spawn((Transform2 { pos, size: 12.0, layer: Layer::Ground, rot: 0.0 }, Render::new(Rgba8::rgb(140, 90, 40)), MapStatic, Log));
    }
    for _ in 0..(n / 2) {
        let pos = Vec2::new(rng.range_f32(0.0, world_w_m), rng.range_f32(0.0, world_h_m));
        world.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: FOOD_NUTRITION }));
    }
}

fn run(a: Args) {
    let (creatures, seconds) = (a.creatures, a.seconds);
    let mut app = App::new();
    let lod = LodSettings { enabled: a.lod, ..LodSettings::default() };
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: a.world, comfort_every: 15, comfort_offset: 0, lod, ..MapsPlugin::default() })
        .insert_resource(Viewport { centre: Vec2::ZERO, size_m: Vec2::ZERO, zoom: a.zoom })
        .insert_resource(Zoom(a.zoom))
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .init_resource::<Snap>()
        .init_resource::<FoodClock>()
        .add_systems(
            FixedUpdate,
            (snapshot_system, food_system, orders_system)
                .chain()
                .in_set(TickSet::Behaviour)
                .before(ActionSet::Attach),
        )
        .add_systems(FixedFirst, camera_system.after(count_tick).before(lod_camera_system))
        .add_systems(FixedUpdate, corpse_system.after(StatsSet::Health))
        .add_systems(FixedUpdate, poop_system.after(ActionSet::Apply))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_world(app.world_mut(), creatures, SEED, a.world);

    let window = PRINT_EVERY_S * TICK_HZ as u64;
    let total = seconds * TICK_HZ as u64;
    let (mut success, mut fail, mut bites, mut kills) = (0u64, [0u64; 4], 0u64, 0u64);
    let mut per_level = [0u64; 4];
    let (mut ms, mut ticks) = (0f64, 0u64);
    let mut last_tick = app.world().resource::<SimTick>().0;
    for k in 1..=total {
        let target = last_tick + 1;
        while app.world().resource::<SimTick>().0 < target {
            app.update();
        }
        last_tick = target;
        let m: ActionsMetrics = *app.world().resource::<ActionsMetrics>();
        success += m.success as u64;
        for i in 0..4 {
            fail[i] += m.fail[i] as u64;
        }
        bites += m.bites as u64;
        kills += m.kills as u64;
        for i in 0..4 {
            per_level[i] += m.bites_per_level[i] as u64;
        }
        ms += m.ms_run + m.ms_bite;
        ticks += 1;
        if k % window == 0 {
            let world = app.world_mut();
            let alive = world.query_filtered::<(), (With<ActionRates>, Without<Dead>)>().iter(world).count() as f64;
            let food: f32 = world.query::<&Edible>().iter(world).map(|e| e.nutrition).sum();
            let running: Vec<String> = (0..9).map(|i| format!("\"{i}\":{}", m.running[i])).collect();
            let us = if alive > 0.0 { ms * 1000.0 / (ticks as f64 * alive) } else { 0.0 };
            println!(
                "{{\"t\":{},\"running\":{{{}}},\"success\":{success},\"fail\":{{\"gone\":{},\"nopath\":{},\"timeout\":{},\"unreachable\":{}}},\"bites\":{bites},\"bites_per_level\":[{},{},{},{}],\"bytes_bite\":[{},{},{},{}],\"kills\":{kills},\"food\":{food:.1},\"us_per_creature\":{us:.3},\"ms_per_tick\":{:.4}}}",
                k / TICK_HZ as u64,
                running.join(","),
                fail[0],
                fail[1],
                fail[2],
                fail[3],
                per_level[0],
                per_level[1],
                per_level[2],
                per_level[3],
                m.bytes_bite[0],
                m.bytes_bite[1],
                m.bytes_bite[2],
                m.bytes_bite[3],
                ms / ticks as f64,
            );
            per_level = [0; 4];
            success = 0;
            fail = [0; 4];
            bites = 0;
            kills = 0;
            ms = 0.0;
            ticks = 0;
        }
    }
}

fn main() {
    run(parse_args());
}
