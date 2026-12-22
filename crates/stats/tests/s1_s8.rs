//! S1-S4, S6-S8 (S5 moved to needs). Headless App with core, maps (testkit) and stats; time driven by
//! ManualDuration at one tick per update, or at the chosen SimSpeed. Seeds are fixed, so runs repeat.

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Resource, ResMut, With, Without, World};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{Curve, CorePlugin, IVec2, Layer, SimTick, Transform2, Vec2, VisionHit, VisionResult, DT};
use maps::{collision_of, footprint_raw, ComfortMap, ComfortSource, MapsPlugin, WorldSize};
use stats::{
    on_bite, Bio, DangerFlag, DeathCause, Dangers, Dead, Died, Sex, StatKind, StatRates, Stats, StatsConfig,
    StatsPlugin,
};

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

/// Every stat updated on every tick, so a 3-tick test sees the change (S1 checks the cadence itself).
fn every_tick() -> StatsConfig {
    StatsConfig { social: 1, toilet: 1, nutrition: 1, communication: 1, health: 1, ..StatsConfig::default() }
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Runs until `n` more ticks have completed.
fn run_ticks(app: &mut App, n: u64) {
    let target = now(app) + n;
    while now(app) < target {
        app.update();
    }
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

fn spawn(app: &mut App, pos: Vec2, layer: Layer, stats: Stats, rates: StatRates, b: Bio, sex: Sex) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos, size: 1.0, layer, rot: 0.0 }, stats, rates, b, sex))
        .id()
}

fn stats_of(app: &App, e: Entity) -> Stats {
    *app.world().get::<Stats>(e).expect("no Stats")
}

fn alive_count(world: &mut World) -> u64 {
    world.query_filtered::<(), (With<Stats>, Without<Dead>)>().iter(world).count() as u64
}

fn full(v: [f32; 7]) -> Stats {
    Stats(v)
}

// ---- S1 Rates -------------------------------------------------------------------------------------

#[test]
fn s1_rates_equal_rate_times_time_for_every_n() {
    // 3 ticks: with every n = 1 a creature is updated 3 times by DT, with n = 3 once by 3 DT. Both give rate x 0.1 s.
    const SOCIAL0: f32 = 50.0;
    const HEALTH0: f32 = 50.0;
    const RATE: f32 = 3.0;
    let t = 3.0 * DT;
    for n in [1u32, 3] {
        let cfg = StatsConfig { social: n, toilet: n, health: n, ..StatsConfig::default() };
        let mut app = build_app(cfg);
        let rates = StatRates { social_decay: RATE, toilet_fill: RATE, health_regen: RATE, ..base_rates() };
        // Satiety and Energy above 50 so regen runs.
        let e = spawn(&mut app, Vec2::ZERO, Layer::Ground, full([100.0, 100.0, 100.0, HEALTH0, 50.0, SOCIAL0, 100.0]), rates, bio(), Sex::Female);
        run_ticks(&mut app, 3);
        let s = stats_of(&app, e);
        let (social, toilet, health) = (s.get(StatKind::Social), s.get(StatKind::Toilet), s.get(StatKind::Health));
        assert!((social - (SOCIAL0 - RATE * t)).abs() <= 1e-4, "social, n {n}: {social}");
        assert!((toilet - (100.0 - RATE * t)).abs() <= 1e-4, "toilet, n {n}: {toilet}");
        assert!((health - (HEALTH0 + RATE * t)).abs() <= 1e-4, "health, n {n}: {health}");
    }
}

// ---- S2 Safety ------------------------------------------------------------------------------------

fn vision(hits: &[(Option<IVec2>, f32)]) -> VisionResult {
    let mut v = ArrayVec::new();
    for &(nearest, dist) in hits {
        v.push(VisionHit { count: nearest.is_some() as u8 as f32, nearest, dist, lod: ln_core::Lod::L3 });
    }
    VisionResult { hits: v, scanned: 0, tick: 0 }
}

#[test]
fn s2_safety_drops_by_linear_weight_and_recovers_at_the_rate() {
    let cfg = StatsConfig { safety: 1, ..StatsConfig::default() };
    let mut app = build_app(cfg);
    let rates = StatRates { safety_recover: 5.0, ..base_rates() };
    let flag = |target: u8| DangerFlag { target, value: 60.0, atten: 10.0 };
    let at = Some(IVec2::ZERO);

    // One flag: 0 m, atten/2 and beyond atten.
    let cases = [(0.0f32, 40.0f32), (5.0, 70.0), (12.0, 100.0)];
    let mut ents = Vec::new();
    for (dist, _) in cases {
        let mut d = ArrayVec::new();
        d.push(flag(0));
        let e = app
            .world_mut()
            .spawn((
                Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground, rot: 0.0 },
                full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
                rates.clone(),
                bio(),
                Sex::Female,
                Dangers(d),
                vision(&[(at, dist)]),
            ))
            .id();
        ents.push(e);
    }
    // Two flags, the larger drop wins: 60 at 0 m beats 80 at 5 m (weight 0.5, drop 40).
    let mut two = ArrayVec::new();
    two.push(DangerFlag { target: 0, value: 60.0, atten: 10.0 });
    two.push(DangerFlag { target: 1, value: 80.0, atten: 10.0 });
    let two_e = app
        .world_mut()
        .spawn((
            Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
            rates.clone(),
            bio(),
            Sex::Female,
            Dangers(two),
            vision(&[(at, 0.0), (at, 5.0)]),
        ))
        .id();

    run_ticks(&mut app, 1);
    for (e, (_, want)) in ents.iter().zip(cases) {
        let got = stats_of(&app, *e).get(StatKind::Safety);
        assert!((got - want).abs() <= 1e-4, "single flag: got {got}, want {want}");
    }
    let got = stats_of(&app, two_e).get(StatKind::Safety);
    assert!((got - 40.0).abs() <= 1e-4, "two flags: got {got}, want 40");

}

/// S2, recovery: with the hit there Safety is 40; with the hit removed it climbs 5 per s (2 ticks).
#[test]
fn s2_safety_climbs_at_the_rate_once_the_hit_is_gone() {
    let mut app = build_app(StatsConfig { safety: 1, ..StatsConfig::default() });
    let rates = StatRates { safety_recover: 5.0, ..base_rates() };
    let at = Some(IVec2::ZERO);
    let mut d = ArrayVec::new();
    d.push(DangerFlag { target: 0, value: 60.0, atten: 10.0 });
    let climb = app
        .world_mut()
        .spawn((
            Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
            rates,
            bio(),
            Sex::Female,
            Dangers(d),
            vision(&[(at, 0.0)]),
        ))
        .id();
    run_ticks(&mut app, 1);
    assert!((stats_of(&app, climb).get(StatKind::Safety) - 40.0).abs() <= 1e-4);
    app.world_mut().get_mut::<VisionResult>(climb).unwrap().hits[0] = VisionHit { count: 0.0, nearest: None, dist: f32::INFINITY, lod: ln_core::Lod::L3 };
    run_ticks(&mut app, 2);
    let got = stats_of(&app, climb).get(StatKind::Safety);
    assert!((got - (40.0 + 5.0 * 2.0 * DT)).abs() <= 1e-4, "after 2 ticks: {got}");
}

/// S2, the top: one tick from 100, Safety stops at 100 and never goes above it.
#[test]
fn s2_safety_never_above_100() {
    let mut app = build_app(StatsConfig { safety: 1, ..StatsConfig::default() });
    let rates = StatRates { safety_recover: 5.0, ..base_rates() };
    let top = app
        .world_mut()
        .spawn((
            Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
            rates,
            bio(),
            Sex::Female,
            Dangers(ArrayVec::new()),
            vision(&[(Some(IVec2::ZERO), 0.0)]),
        ))
        .id();
    app.world_mut().get_mut::<Stats>(top).unwrap().0[StatKind::Safety.index()] = 99.99;
    run_ticks(&mut app, 1);
    assert_eq!(stats_of(&app, top).get(StatKind::Safety), 100.0, "never above 100");
}

// ---- S3 Comfort -----------------------------------------------------------------------------------

#[test]
fn s3_comfort_equals_brute_force_mean_over_expanded_clipped_square() {
    let mut app = build_app(StatsConfig { comfort: 1, ..StatsConfig::default() });
    let sources = [
        (Vec2::new(5.0, 5.0), 1.0, Layer::Ground, 0.8),
        (Vec2::new(5.2, 5.2), 3.0, Layer::Ground, -0.6),
        (Vec2::new(0.05, 0.05), 2.0, Layer::Ground, 0.4),
        (Vec2::new(0.1, 15.0), 3.0, Layer::Ground, 0.5),
        (Vec2::new(25.5, 15.5), 1.0, Layer::Crowd, -0.9),
    ];
    for (pos, size, layer, v) in sources {
        app.world_mut().spawn((Transform2 { pos, size, layer, rot: 0.0 }, ComfortSource::new(v)));
    }
    let creatures = [
        (Vec2::new(5.0, 5.0), 1.0, Layer::Ground),
        (Vec2::new(5.0, 5.0), 3.0, Layer::Ground),
        (Vec2::new(0.1, 0.1), 3.0, Layer::Ground),
        (Vec2::new(0.05, 0.05), 1.0, Layer::Ground),
        (Vec2::new(25.5, 15.5), 1.0, Layer::Crowd),
        (Vec2::new(25.0, 15.0), 3.0, Layer::Crowd),
        (Vec2::new(0.1, 15.0), 3.0, Layer::Ground),
    ];
    let ents: Vec<Entity> = creatures
        .iter()
        .map(|&(pos, size, layer)| {
            app.world_mut()
                .spawn((
                    Transform2 { pos, size, layer, rot: 0.0 },
                    Stats([50.0; 7]),
                    base_rates(),
                    bio(),
                    Sex::Female,
                ))
                .id()
        })
        .collect();
    run_ticks(&mut app, 1);

    let ws = WorldSize::V0;
    let world = app.world();
    let map = world.resource::<ComfortMap>();
    let st = world.resource::<lod::LodState>();
    // Guard: the map must hold the sources, or every creature would match a zero map.
    assert!(map.read(st, collision_of(Layer::Ground.group()), ln_core::IVec2::new(50, 50)).abs() > 0.1, "comfort map is empty");
    for (e, (pos, size, layer)) in ents.iter().zip(creatures) {
        // Brute force: every texel of the world, kept when inside the footprint expanded by 1 and clipped.
        let r = footprint_raw(pos, size).expand(1);
        let cl = collision_of(layer.group());
        let (mut sum, mut n) = (0.0f64, 0u32);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                if x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1 {
                    sum += map.read(st, cl, ln_core::IVec2::new(x, y)) as f64;
                    n += 1;
                }
            }
        }
        let want = ((sum / n as f64 + 1.0) * 50.0) as f32;
        let got = stats_of(&app, *e).get(StatKind::Comfort);
        assert!((got - want).abs() <= 1e-4, "creature at {pos:?} size {size}: got {got}, want {want}");
    }
}

// ---- S4 Starvation chance -------------------------------------------------------------------------

#[test]
fn s4_starvation_chance_follows_the_curve_for_both_cadences() {
    // The chance per roll of n ticks: 1 - (1 - p)^(n / 30), p from the curve at the Satiety.
    let curve = Curve::new(&[(0.0, 0.10), (100.0, 0.02)]).expect("valid curve");
    let rates = StatRates { starve_below: 50.0, starve_curve: curve.clone(), ..base_rates() };
    for sat in [5.0f32, 10.0, 20.0] {
        let p = curve.sample(sat) as f64;
        for n in [1u32, 30] {
            let want = 1.0 - (1.0 - p).powf(n as f64 / 30.0);
            let got = stats::rules::starve_chance(&rates, sat, n).per_roll();
            assert!((got - want).abs() < 1e-9, "satiety {sat}, n {n}: {got} vs {want}");
        }
    }
}

#[test]
fn s4_starvation_rolls_only_below_starve_below() {
    // A curve of 1 per s: a roll always succeeds. One tick: the creature below starve_below dies Starved with its
    // Health kept; the one above does not roll.
    let certain = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).expect("valid curve");
    let mut app = build_app(StatsConfig { nutrition: 1, ..StatsConfig::default() });
    let rates = StatRates { starve_below: 50.0, starve_curve: certain, ..base_rates() };
    let low = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([10.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]), rates.clone(), bio(), Sex::Female);
    let high = spawn(&mut app, Vec2::new(2.0, 1.0), Layer::Ground, full([60.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    run_ticks(&mut app, 1);
    let died = std::mem::take(&mut app.world_mut().resource_mut::<Recorder>().0);
    assert_eq!(died.len(), 1);
    assert_eq!((died[0].entity, died[0].cause), (low, DeathCause::Starved));
    assert_eq!(stats_of(&app, low).get(StatKind::Health), 50.0, "starved creature lost health");
    assert!(app.world().get::<Dead>(high).is_none());
    assert_eq!(alive_count(app.world_mut()), 1);
}

// ---- S6 Communication -----------------------------------------------------------------------------

#[test]
fn s6_lonely_males_lose_health_and_females_and_social_males_do_not() {
    let mut app = build_app(every_tick());
    let rates = StatRates { lonely_below: 30.0, lonely_health_loss: 0.5, ..base_rates() };
    let lonely_m = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 10.0, 0.0]), rates.clone(), bio(), Sex::Male);
    let lonely_f = spawn(&mut app, Vec2::new(2.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 10.0, 0.0]), rates.clone(), bio(), Sex::Female);
    let social_m = spawn(&mut app, Vec2::new(3.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 50.0, 0.0]), rates.clone(), bio(), Sex::Male);
    run_ticks(&mut app, 3);
    let t = 3.0 * DT as f64;
    let h = |e| stats_of(&app, e).get(StatKind::Health) as f64;
    assert!((h(lonely_m) - (100.0 - 0.5 * t)).abs() <= 1e-3, "lonely male: {}", h(lonely_m));
    assert!((h(lonely_f) - 100.0).abs() <= 1e-3, "lonely female: {}", h(lonely_f));
    assert!((h(social_m) - 100.0).abs() <= 1e-3, "social male: {}", h(social_m));
}

// ---- S7 Toilet ------------------------------------------------------------------------------------

/// S7: a bite takes Toilet down by toilet_per_bite x metabolism, and the fill goes on from there (3 ticks).
#[test]
fn s7_toilet_falls_by_bites_and_fill_goes_on() {
    let mut app = build_app(every_tick());
    let rates = StatRates { toilet_fill: 0.5, toilet_per_bite: 3.0, health_regen: 0.0, ..base_rates() };
    let b = Bio { max_speed: 1.0, metabolism: 2.0, recovery: 1.0 };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 100.0]), rates.clone(), b, Sex::Female);
    // Toilet falls like the other stats: 100 is an empty bowel. The fill over 3 ticks is 0.5 x 2 x 3 DT.
    let want = 100.0 - 0.5 * 2.0 * 3.0 * DT;
    // One bite before the ticks: Toilet -= toilet_per_bite x metabolism = 6.
    {
        let world = app.world_mut();
        let mut s = *world.get::<Stats>(e).unwrap();
        on_bite(&mut s, &rates, &b, 0.0);
        *world.get_mut::<Stats>(e).unwrap() = s;
    }
    run_ticks(&mut app, 3);
    let got = stats_of(&app, e).get(StatKind::Toilet);
    assert!((got - (want - 6.0)).abs() <= 1e-4, "bite, then 3 ticks of fill: got {got}, want {}", want - 6.0);
}

/// S7: Toilet stops at 0 and sends nothing (1 tick).
#[test]
fn s7_toilet_stops_at_0_and_sends_nothing() {
    let mut app = build_app(every_tick());
    let rates1 = StatRates { toilet_fill: 1.0, ..base_rates() };
    let top = spawn(&mut app, Vec2::new(2.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.01]), rates1, bio(), Sex::Female);
    run_ticks(&mut app, 1);
    assert_eq!(stats_of(&app, top).get(StatKind::Toilet), 0.0);
    assert!(app.world().resource::<Recorder>().0.is_empty(), "toilet sent a message");
}


// ---- S8 Death -------------------------------------------------------------------------------------

/// Runs `n` ticks and returns the Died messages sent in them.
fn run_n(app: &mut App, n: u64) -> Vec<Died> {
    app.world_mut().resource_mut::<Recorder>().0.clear();
    run_ticks(app, n);
    std::mem::take(&mut app.world_mut().resource_mut::<Recorder>().0)
}

/// S8, Health: a creature at Health 0 dies on the first tick with cause Health. Two more ticks send nothing and change
/// nothing.
#[test]
fn s8_health_death_is_sent_once_and_stats_stop() {
    let mut app = build_app(StatsConfig::default());
    let rates = StatRates { social_decay: 0.2, ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 0.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    let died = run_n(&mut app, 1);
    assert_eq!(died.len(), 1, "health death: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Health);
    assert_eq!(died[0].entity, e);
    assert!(app.world().get::<Dead>(e).is_some(), "no Dead marker");
    let frozen = stats_of(&app, e);
    let after = run_n(&mut app, 2);
    assert!(after.is_empty(), "a dead creature sent {} more messages", after.len());
    assert_eq!(stats_of(&app, e), frozen, "stats changed after death");
}

/// S8, starvation: a creature that starves dies with cause Starved, Health untouched, once.
#[test]
fn s8_starvation_death_is_sent_once_with_its_cause() {
    let starving = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).expect("valid curve");
    let mut app = build_app(StatsConfig { nutrition: 1, ..StatsConfig::default() });
    let rates = StatRates { starve_below: 50.0, starve_curve: starving, ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([5.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    let died = run_n(&mut app, 1);
    assert_eq!(died.len(), 1, "starvation: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Starved);
    assert_eq!(stats_of(&app, e).get(StatKind::Health), 50.0);
    let after = run_n(&mut app, 2);
    assert!(after.is_empty(), "starvation sent {} more messages", after.len());
}

/// S8, both causes on one tick: one message. Nutrition runs before Health, so the cause is Starved.
#[test]
fn s8_both_causes_on_one_tick_send_one_message() {
    let starving = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).expect("valid curve");
    let mut app = build_app(StatsConfig { nutrition: 1, ..StatsConfig::default() });
    let rates = StatRates { starve_below: 50.0, starve_curve: starving, ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([5.0, 100.0, 100.0, 0.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    let died = run_n(&mut app, 1);
    assert_eq!(died.len(), 1, "both causes: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Starved);
    assert_eq!(died[0].entity, e);
    assert!(app.world().get::<Dead>(e).is_some());
}
