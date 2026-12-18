//! Headless run of the DNA scenario: creatures of minnow, carp and pike (assets/*.ron) with random positions, sexes,
//! ages and Social values. Idle creatures socialise toward a same-species creature or wander. JSON lines only, one
//! per sim second of the metrics so far (cumulative counts).
//! cargo run -p dna --release --example run -- --creatures 200 --seconds 120 --seed 9

use std::time::Duration;

use actions::{ActionChain, ActionRates, ActionSet, ActionsPlugin, Order, Target};
use actions::ids::SOCIALIZE;
use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, Local, Query, Res, Without, World};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::CommandQueue;
use bevy_math::Vec2;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use dna::build::{build_creature, Species};
use dna::chain::{signature, Dna};
use dna::species::{load_species, SpeciesId, SpeciesRegistry};
use dna::{DnaConfig, DnaMetrics, DnaPlugin};
use ln_core::{ActionId, ColorMask, CorePlugin, Layer, SimRng, SimTick, TickSet, Transform2, DT, TICK_HZ};
use maps::{MapsPlugin, WorldSize};
use pathfinding::PathfindingPlugin;
use physics::PhysicsPlugin;
use stats::{Dead, Sex, StatsPlugin};

const TICK_NS: u64 = 33_333_334;
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const WANDER: ActionId = ActionId(0);

const SPECIES: [(&str, &str); 3] = [
    ("minnow", include_str!("../assets/minnow.ron")),
    ("carp", include_str!("../assets/carp.ron")),
    ("pike", include_str!("../assets/pike.ron")),
];

fn parse_args() -> (u32, u64, u64) {
    let (mut creatures, mut seconds, mut seed) = (200u32, 120u64, 9u64);
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--creatures" => creatures = args[i + 1].parse().expect("--creatures takes an integer"),
            "--seconds" => seconds = args[i + 1].parse().expect("--seconds takes an integer"),
            "--seed" => seed = args[i + 1].parse().expect("--seed takes an integer"),
            _ => {}
        }
        i += 2;
    }
    (creatures, seconds, seed)
}

/// Loads the three species into the registry, returning their Dna (with ids).
fn species_dnas(world: &mut World) -> Vec<(Dna, &'static str)> {
    let mut out = Vec::new();
    let mut reg = world.resource_mut::<SpeciesRegistry>();
    for (name, text) in SPECIES {
        let d = load_species(text).expect("species file loads");
        let id = reg.add_loaded(name, signature(&d));
        out.push((d.with_species(id), name));
    }
    out
}

/// Spawns the population: species by turns, random sexes, ages (up to half a lifespan) and Social.
fn spawn_world(world: &mut World, n: u32, seed: u64) {
    let species = species_dnas(world);
    let mut rng = SimRng::from_seed(seed);
    for k in 0..n {
        let (dna, _) = &species[(k as usize) % species.len()];
        let sex = if rng.next_f32() < 0.5 { Sex::Male } else { Sex::Female };
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let lifespan = dna::build::decode(dna).aging.lifespan;
        let age = rng.range_f32(0.0, lifespan * 0.5);
        let mut queue = CommandQueue::default();
        let e = {
            let mut cmd = Commands::new(&mut queue, world);
            build_creature(&mut cmd, dna.clone(), sex, pos, age)
        };
        queue.apply(world);
        let social = rng.range_f32(30.0, 100.0);
        if let Some(mut s) = world.get_mut::<stats::Stats>(e) {
            s.set(stats::StatKind::Social, social);
        }
    }
}

/// Idle creatures: 80% socialise towards a same-species creature (its position at the last snapshot), else wander.
fn orders_system(
    tick: Res<SimTick>,
    mut rng: Local<Option<SimRng>>,
    mut snap: Local<Vec<(Entity, SpeciesId, Vec2)>>,
    mut q: Query<(Entity, &Species, &Transform2, &mut ActionChain), Without<Dead>>,
) {
    if tick.0 % 15 != 0 {
        return;
    }
    snap.clear();
    for (e, s, t, _) in q.iter() {
        snap.push((e, s.0, t.pos));
    }
    let rng = rng.get_or_insert_with(|| SimRng::from_seed(0xD9A ^ tick.0));
    for (e, sp, _, mut chain) in q.iter_mut() {
        if !chain.is_idle() {
            continue;
        }
        let mates: Vec<Vec2> = snap.iter().filter(|(o, s, _)| *o != e && *s == sp.0).map(|(_, _, p)| *p).collect();
        if !mates.is_empty() && rng.next_f32() < 0.8 {
            let p = mates[rng.range_u32(0, mates.len() as u32) as usize];
            chain.push(Order { action: SOCIALIZE, target: Some(Target { pos: p, layer: Layer::Ground, mask: ColorMask::EMPTY }) });
        } else {
            chain.push(Order { action: WANDER, target: None });
        }
    }
}

fn metrics_line(t: f64, m: &DnaMetrics, alive: usize, species: &[(SpeciesId, usize)], reg: &SpeciesRegistry) -> String {
    let per: Vec<String> = species
        .iter()
        .map(|(id, n)| format!("\"{}\":{}", reg.get(*id).map(|i| i.name.as_str()).unwrap_or("?"), n))
        .collect();
    let mean_match = if m.takes > 0 { m.match_sum / m.takes as f32 } else { 0.0 };
    format!(
        "{{\"t\":{t:.0},\"creatures\":{alive},\"species\":{{{}}},\"species_count\":{},\"sprays\":{},\"samples\":{},\"takes\":{},\"rejected\":{},\"conceptions\":{},\"births\":{},\"new_species\":{},\"mean_match\":{mean_match:.3},\"ms\":{:.4}}}",
        per.join(","),
        reg.len(),
        m.sprays,
        m.samples_alive,
        m.takes,
        m.rejected,
        m.conceptions,
        m.births,
        m.new_species,
        m.ms,
    )
}

fn main() {
    let (creatures, seconds, seed) = parse_args();
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .add_plugins(DnaPlugin)
        .insert_resource(DnaConfig::default())
        .add_systems(FixedUpdate, orders_system.before(ActionSet::Attach).in_set(TickSet::Behaviour))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    spawn_world(app.world_mut(), creatures, seed);

    let total = seconds * TICK_HZ as u64;
    let mut last = app.world().resource::<SimTick>().0;
    for k in 1..=total {
        let target = last + 1;
        while app.world().resource::<SimTick>().0 < target {
            app.update();
        }
        last = target;
        if k % TICK_HZ as u64 == 0 {
            let world = app.world_mut();
            let mut counts: Vec<(SpeciesId, usize)> = Vec::new();
            let mut alive = 0usize;
            for (s, _) in world.query_filtered::<(&Species, &ActionRates), Without<Dead>>().iter(world) {
                alive += 1;
                match counts.iter_mut().find(|(id, _)| *id == s.0) {
                    Some(c) => c.1 += 1,
                    None => counts.push((s.0, 1)),
                }
            }
            let m = *world.resource::<DnaMetrics>();
            let reg = world.resource::<SpeciesRegistry>();
            println!("{}", metrics_line(k as f64 * DT as f64, &m, alive, &counts, reg));
        }
    }
}
