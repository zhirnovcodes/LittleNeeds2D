//! Headless run: a testkit world of drifting bodies; `--creatures` of them carry stats (no physics,
//! no vision, no stand-in actions, so Satiety only falls by starvation rolls). One JSON line per 10 sim s.
//! cargo run -p stats --release --example run -- --creatures 2000 --seconds 60

use std::time::Duration;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{With, Without, World};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{Curve, CorePlugin, SimRng, SimTick, TickSet, TICK_HZ};
use maps::testkit::{drift_system, spawn_random, Velocity};
use maps::{MapsPlugin, WorldSize};
use stats::{Bio, Dead, Sex, StatRates, Stats, StatsMetrics, StatsPlugin};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 7;
const PRINT_EVERY_S: u64 = 10;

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

/// Random rates around sane values, one set per creature.
fn rates(rng: &mut SimRng) -> StatRates {
    let mut r = |lo: f32, hi: f32| rng.range_f32(lo, hi);
    StatRates {
        safety_recover: r(2.0, 6.0),
        social_decay: r(0.0, 0.5),
        toilet_fill: r(0.5, 2.0),
        toilet_per_bite: r(2.0, 6.0),
        health_regen: r(0.0, 0.5),
        starve_below: 30.0,
        starve_curve: Curve::new(&[(0.0, 0.2), (30.0, 0.0)]).expect("valid curve"),
        lonely_below: 30.0,
        lonely_health_loss: r(0.0, 0.2),
    }
}

/// Stats on the first n testkit bodies (the ones with Velocity).
fn give_stats(app: &mut App, n: u32) {
    let mut rng = SimRng::from_seed(SEED ^ 0x57A7);
    let ids: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<Velocity>>()
        .iter(app.world())
        .take(n as usize)
        .collect();
    for e in ids {
        // Satiety starts low (0 to 60) because nothing here eats: some creatures starve.
        let s = Stats([
            rng.range_f32(0.0, 60.0),
            rng.range_f32(40.0, 100.0),
            100.0,
            rng.range_f32(40.0, 100.0),
            50.0,
            rng.range_f32(0.0, 100.0),
            rng.range_f32(0.0, 100.0),
        ]);
        let bio = Bio {
            max_speed: rng.range_f32(0.2, 1.5),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let sex = if rng.next_f32() < 0.5 { Sex::Male } else { Sex::Female };
        let r = rates(&mut rng);
        app.world_mut().entity_mut(e).insert((s, bio, sex, r));
    }
}

/// Mean of each stat over the living creatures, in StatKind order.
fn averages(world: &mut World) -> ([f64; 7], u64) {
    let mut sum = [0f64; 7];
    let mut n = 0u64;
    let mut q = world.query_filtered::<&Stats, Without<Dead>>();
    for s in q.iter(world) {
        for (i, v) in s.0.iter().enumerate() {
            sum[i] += *v as f64;
        }
        n += 1;
    }
    let mut avg = [0f64; 7];
    if n > 0 {
        for i in 0..7 {
            avg[i] = sum[i] / n as f64;
        }
    }
    (avg, n)
}

fn run(creatures: u32, seconds: u64) {
    let ws = WorldSize::V0;
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: ws, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(StatsPlugin)
        .add_systems(FixedUpdate, drift_system.in_set(TickSet::Physics))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_random(app.world_mut(), ws, creatures, SEED);
    give_stats(&mut app, creatures);

    let names = ["satiety", "energy", "safety", "health", "comfort", "social", "toilet"];
    let window = PRINT_EVERY_S * TICK_HZ as u64;
    let (mut died, mut starved) = (0u64, 0u64);
    let (mut ms, mut updated) = (0f64, 0u64);
    let total = seconds * TICK_HZ as u64;
    for k in 1..=total {
        let target = app.world().resource::<SimTick>().0 + 1;
        while app.world().resource::<SimTick>().0 < target {
            app.update();
        }
        let m = *app.world().resource::<StatsMetrics>();
        died += m.died as u64;
        starved += m.starved as u64;
        ms += m.ms;
        updated += m.updated as u64;
        if k % window == 0 {
            let (avg, alive) = averages(app.world_mut());
            let t = k / TICK_HZ as u64;
            let us_per = if updated == 0 { 0.0 } else { ms * 1000.0 / updated as f64 };
            let mut avg_json = String::new();
            for (i, name) in names.iter().enumerate() {
                if i > 0 {
                    avg_json.push(',');
                }
                avg_json.push_str(&format!("\"{name}\":{:.2}", avg[i]));
            }
            println!(
                "{{\"t\":{t},\"alive\":{alive},\"died\":{died},\"starved\":{starved},\"avg\":{{{avg_json}}},\"us_per_creature\":{us_per:.3},\"ms_per_tick\":{:.4}}}",
                ms / window as f64,
            );
            ms = 0.0;
            updated = 0;
        }
    }
}

fn main() {
    let (creatures, seconds) = parse_args();
    run(creatures, seconds);
}
