//! Headless run: a testkit-free world of creatures and food that receive random orders, as on the Actions
//! tab. Stand-ins play the sim's part: a corpse for each death, a poop for each SpawnRequest.
//! JSON lines only, one per 10 sim s.
//! cargo run -p actions --release --example run -- --creatures 2000 --seconds 60

use std::time::Duration;

use actions::bite::SpawnRequest;
use actions::chain::{ActionChain, Order, Target};
use actions::ids::{ATTACK, EAT, FLEE, REST, SOCIALIZE, TOILET};
use ln_core::ActionId;
use actions::{ActionRates, ActionSet, ActionsMetrics, ActionsPlugin};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Commands, Component, Local, Query, Res, ResMut, Resource, With, Without, World};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ColorMask, CorePlugin, Curve, Layer, Render, Rgba8, SimRng, SimTick, TickSet, Transform2, Vec2, DT, TICK_HZ};
use maps::{MapStatic, MapsPlugin, Edible, WorldSize};
use pathfinding::PathfindingPlugin;
use physics::scenario::spawn_body;
use physics::PhysicsPlugin;
use stats::{Bio, Died, Dead, StatRates, Stats, StatsPlugin, StatsSet};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 9;
const PRINT_EVERY_S: u64 = 10;
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
/// Orders per creature: a random action is pushed while the queue holds fewer than this.
const QUEUE_BELOW: usize = 2;
/// Food dots per sim second, and their nutrition.
const FOOD_RATE: f32 = 1.0;
const FOOD_NUTRITION: f32 = 30.0;
const CORPSE_NUTRITION: f32 = 40.0;
const POOP_NUTRITION: f32 = 5.0;

fn parse_args() -> (u32, u64) {
    let (mut creatures, mut seconds) = (2000u32, 60u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--creatures" => creatures = args[i + 1].parse().expect("--creatures takes an integer"),
            "--seconds" => seconds = args[i + 1].parse().expect("--seconds takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (creatures, seconds)
}

/// Marks a log: a MapStatic that REST orders go to.
#[derive(Component)]
struct Log;

/// Positions of the moving creatures, food and logs, rebuilt each tick for the random orders.
#[derive(Resource, Default)]
struct Snap {
    creatures: Vec<Vec2>,
    food: Vec<Vec2>,
    logs: Vec<Vec2>,
}

#[derive(Resource, Default)]
struct FoodClock(f32);

fn snapshot_system(
    mut snap: ResMut<Snap>,
    creatures: Query<&Transform2, With<ActionRates>>,
    food: Query<(&Transform2, &Edible)>,
    logs: Query<&Transform2, With<Log>>,
) {
    snap.creatures.clear();
    snap.creatures.extend(creatures.iter().map(|t| t.pos));
    snap.food.clear();
    snap.food.extend(food.iter().map(|(t, _)| t.pos));
    snap.logs.clear();
    snap.logs.extend(logs.iter().map(|t| t.pos));
}

/// Keeps food coming: FOOD_RATE dots per sim second on random ground.
fn food_system(mut commands: Commands, mut clock: ResMut<FoodClock>, mut rng: Local<SimRng>) {
    clock.0 += FOOD_RATE * DT;
    while clock.0 >= 1.0 {
        clock.0 -= 1.0;
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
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
        let near = |rng: &mut SimRng| -> Option<Vec2> {
            for _ in 0..8 {
                if n == 0 {
                    break;
                }
                let p = snap.creatures[rng.range_u32(0, n as u32) as usize];
                if p != t.pos && p.distance(t.pos) <= 10.0 {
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
            near(rng).map(|p| Order { action: ATTACK, target: Some(Target { pos: p, layer: t.layer, mask: ColorMask::EMPTY }) })
        } else if r < 0.80 {
            near(rng).map(|p| Order { action: FLEE, target: Some(Target { pos: p, layer: t.layer, mask: ColorMask::EMPTY }) })
        } else if r < 0.85 {
            pick(&snap.logs, rng).map(|p| Order { action: REST, target: Some(Target { pos: p, layer: Layer::Ground, mask: ColorMask::EMPTY }) })
        } else if r < 0.95 {
            near(rng).map(|p| Order { action: SOCIALIZE, target: Some(Target { pos: p, layer: t.layer, mask: ColorMask::EMPTY }) })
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

fn spawn_world(world: &mut World, n: u32, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    for _ in 0..n {
        let colour = Rgba8::rgb(
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
        );
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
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
        let pos = Vec2::new(rng.range_f32(1.0, WORLD_W_M - 1.0), rng.range_f32(1.0, WORLD_H_M - 1.0));
        world.spawn((Transform2 { pos, size: 12.0, layer: Layer::Ground, rot: 0.0 }, Render::new(Rgba8::rgb(140, 90, 40)), MapStatic, Log));
    }
    for _ in 0..(n / 2) {
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        world.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: FOOD_NUTRITION }));
    }
}

fn run(creatures: u32, seconds: u64) {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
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
        .add_systems(FixedUpdate, corpse_system.after(StatsSet::Health))
        .add_systems(FixedUpdate, poop_system.after(ActionSet::Apply))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_world(app.world_mut(), creatures, SEED);

    let window = PRINT_EVERY_S * TICK_HZ as u64;
    let total = seconds * TICK_HZ as u64;
    let (mut success, mut fail, mut bites, mut kills) = (0u64, [0u64; 4], 0u64, 0u64);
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
        ms += m.ms_run + m.ms_bite;
        ticks += 1;
        if k % window == 0 {
            let world = app.world_mut();
            let alive = world.query_filtered::<(), (With<ActionRates>, Without<Dead>)>().iter(world).count() as f64;
            let food: f32 = world.query::<&Edible>().iter(world).map(|e| e.nutrition).sum();
            let running: Vec<String> = (0..9).map(|i| format!("\"{i}\":{}", m.running[i])).collect();
            let us = if alive > 0.0 { ms * 1000.0 / (ticks as f64 * alive) } else { 0.0 };
            println!(
                "{{\"t\":{},\"running\":{{{}}},\"success\":{success},\"fail\":{{\"gone\":{},\"nopath\":{},\"timeout\":{},\"unreachable\":{}}},\"bites\":{bites},\"kills\":{kills},\"food\":{food:.1},\"us_per_creature\":{us:.3},\"ms_per_tick\":{:.4}}}",
                k / TICK_HZ as u64,
                running.join(","),
                fail[0],
                fail[1],
                fail[2],
                fail[3],
                ms / ticks as f64,
            );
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
    let (creatures, seconds) = parse_args();
    run(creatures, seconds);
}
