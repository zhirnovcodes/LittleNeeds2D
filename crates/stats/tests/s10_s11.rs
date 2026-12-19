//! S10-S11: the DNA check in the health system. Headless App with core, maps (testkit) and stats, one tick per update.
//! Seeds are fixed. Each test runs at most 3 ticks after setup.

use std::time::Duration;

use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Resource, ResMut, World};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{in_slice, Curve, CorePlugin, Layer, SimTick, Transform2, Vec2};
use maps::{MapsPlugin, WorldSize};
use stats::{Bio, Died, DeathCause, Dead, DnaRef, Sex, StatKind, StatRates, Stats, StatsConfig, StatsMetrics, StatsPlugin};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 11;

#[derive(Resource, Default)]
struct Recorder(Vec<Died>);

fn record(mut r: MessageReader<Died>, mut rec: ResMut<Recorder>) {
    for m in r.read() {
        rec.0.push(*m);
    }
}

fn build_app(cfg: StatsConfig) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 1, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(StatsPlugin)
        .insert_resource(cfg)
        .init_resource::<Recorder>()
        .add_systems(Last, record)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Runs updates until one more tick has completed. Returns that tick.
fn step(app: &mut App) -> u64 {
    let target = now(app) + 1;
    while now(app) < target {
        app.update();
    }
    now(app)
}

fn base_rates() -> StatRates {
    StatRates {
        safety_recover: 0.0,
        social_decay: 0.0,
        toilet_fill: 0.0,
        toilet_per_bite: 0.0,
        health_regen: 0.0,
        starve_below: 0.0,
        starve_curve: Curve::linear(),
        lonely_below: 0.0,
        lonely_health_loss: 0.0,
    }
}

fn bio() -> Bio {
    Bio { max_speed: 1.0, metabolism: 1.0, recovery: 1.0 }
}

/// A creature at Health 80 with regen 0. Satiety and Energy are full, so nothing else dies.
fn spawn(app: &mut App, dna: Option<Entity>) -> Entity {
    let stats = Stats([100.0, 100.0, 100.0, 80.0, 50.0, 100.0, 0.0]);
    let t = Transform2 { pos: Vec2::new(1.0, 1.0), size: 1.0, layer: Layer::Ground, rot: 0.0 };
    let mut e = app.world_mut().spawn((t, stats, base_rates(), bio(), Sex::Female));
    if let Some(d) = dna {
        e.insert(DnaRef(d));
    }
    e.id()
}

/// An entity that existed and was despawned: its ID names no DNA.
fn gone_id(world: &mut World) -> Entity {
    let e = world.spawn_empty().id();
    world.despawn(e);
    e
}

fn health_of(app: &App, e: Entity) -> f32 {
    app.world().get::<Stats>(e).expect("no Stats").get(StatKind::Health)
}

fn deaths(app: &App) -> Vec<Died> {
    app.world().resource::<Recorder>().0.clone()
}

/// S10: a DnaRef to a despawned entity sets Health to 0 and kills once with cause Health. A DnaRef to a living entity
/// and a creature without DnaRef keep their Health.
#[test]
fn s10_missing_dna_sets_health_to_zero() {
    let mut app = build_app(StatsConfig { dna_check: 1, ..StatsConfig::default() });
    let living = app.world_mut().spawn_empty().id();
    let gone = gone_id(app.world_mut());
    let missing = spawn(&mut app, Some(gone));
    let with_dna = spawn(&mut app, Some(living));
    let no_ref = spawn(&mut app, None);

    step(&mut app);

    assert_eq!(health_of(&app, missing), 0.0, "missing DNA: Health");
    assert_eq!(health_of(&app, with_dna), 80.0, "living DNA: Health");
    assert_eq!(health_of(&app, no_ref), 80.0, "no DnaRef: Health");
    let died = deaths(&app);
    assert_eq!(died.len(), 1, "deaths: {}", died.len());
    assert_eq!(died[0].entity, missing);
    assert_eq!(died[0].cause, DeathCause::Health);
    assert!(app.world().get::<Dead>(missing).is_some(), "no Dead marker");
    let no_dna = app.world().resource::<StatsMetrics>().no_dna;
    assert_eq!(no_dna, 1, "no_dna");
}

/// S11: a creature without DNA dies on the tick its slice of the check comes round, and on no other tick.
#[test]
fn s11_dna_check_follows_its_interval() {
    let mut app = build_app(StatsConfig { dna_check: 3, ..StatsConfig::default() });
    let gone = gone_id(app.world_mut());
    let creatures: Vec<Entity> = (0..3).map(|_| spawn(&mut app, Some(gone))).collect();

    for _ in 0..3 {
        let before = deaths(&app).len();
        let tick = step(&mut app);
        let now_died: Vec<Entity> = deaths(&app)[before..].iter().map(|d| d.entity).collect();
        for &e in &creatures {
            let due = in_slice(e.index_u32(), 3, tick);
            assert_eq!(now_died.contains(&e), due, "tick {tick}: creature {:?} died {}, due {due}", e, now_died.contains(&e));
        }
    }
    assert_eq!(deaths(&app).len(), 3, "each creature dies once");
}
