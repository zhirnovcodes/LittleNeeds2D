//! S1-S4, S6-S8 (S5 moved to needs). Headless App with core, maps (testkit) and stats; time driven by
//! ManualDuration at one tick per update, or at the chosen SimSpeed. Seeds are fixed, so runs repeat.

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Resource, ResMut, With, Without, World};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{Curve, CorePlugin, IVec2, Layer, SimSpeed, SimTick, Transform2, Vec2, VisionHit, VisionResult, DT};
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
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 1, comfort_offset: 0 })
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
        .spawn((Transform2 { pos, size: 1.0, layer }, stats, rates, b, sex))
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
fn s1_rates_equal_rate_times_time_at_both_speeds_and_every_n() {
    // Values stay small (under 2) so 9,000 f32 additions stay within 1e-3 (each rounds by at most
    // 2^-24 of the value). Rates are tiny for the same reason.
    const SOCIAL0: f32 = 2.0;
    const TOILET_RATE: f32 = 0.005;
    const HEALTH0: f32 = 0.5;
    const HEALTH_RATE: f32 = 0.003;
    for speed in [SimSpeed::X0_5, SimSpeed::X4] {
        for n in [1u32, 5, 15, 30] {
            let cfg = StatsConfig { social: n, toilet: n, health: n, ..StatsConfig::default() };
            let mut app = build_app(cfg);
            *app.world_mut().resource_mut::<SimSpeed>() = speed;
            let rates = StatRates {
                social_decay: 0.005,
                toilet_fill: TOILET_RATE,
                health_regen: HEALTH_RATE,
                ..base_rates()
            };
            // Satiety and Energy above 50 so regen runs. Health starts above 0 so it is not dead.
            let e = spawn(
                &mut app,
                Vec2::ZERO,
                Layer::Ground,
                full([100.0, 100.0, 100.0, HEALTH0, 50.0, SOCIAL0, 0.0]),
                rates,
                bio(),
                Sex::Female,
            );
            run_ticks(&mut app, 9_000);
            let s = stats_of(&app, e);
            let ctx = format!("speed {speed:?}, n {n}");
            let social = s.get(StatKind::Social);
            let toilet = s.get(StatKind::Toilet);
            let health = s.get(StatKind::Health);
            assert!((social - (SOCIAL0 - 0.005 * 300.0)).abs() <= 1e-3, "social, {ctx}: {social}");
            assert!((toilet - TOILET_RATE * 300.0).abs() <= 1e-3, "toilet, {ctx}: {toilet}");
            assert!((health - (HEALTH0 + HEALTH_RATE * 300.0)).abs() <= 1e-3, "health, {ctx}: {health}");
            assert!(app.world().get::<Dead>(e).is_none(), "{ctx}: died");
        }
    }
}

// ---- S2 Safety ------------------------------------------------------------------------------------

fn vision(hits: &[(Option<IVec2>, f32)]) -> VisionResult {
    let mut v = ArrayVec::new();
    for &(nearest, dist) in hits {
        v.push(VisionHit { count: nearest.is_some() as u32, nearest, dist });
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
                Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground },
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
            Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground },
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

    // Hit removed: Safety falls to 40 with the hit, then climbs 5 per s back to 100, never faster.
    let mut d = ArrayVec::new();
    d.push(flag(0));
    let climb = app
        .world_mut()
        .spawn((
            Transform2 { pos: Vec2::ZERO, size: 1.0, layer: Layer::Ground },
            full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
            rates.clone(),
            bio(),
            Sex::Female,
            Dangers(d),
            vision(&[(at, 0.0)]),
        ))
        .id();
    run_ticks(&mut app, 1);
    assert!((stats_of(&app, climb).get(StatKind::Safety) - 40.0).abs() <= 1e-4);
    app.world_mut().get_mut::<VisionResult>(climb).unwrap().hits[0] = VisionHit { count: 0, nearest: None, dist: f32::INFINITY };
    run_ticks(&mut app, 30);
    let one_s = stats_of(&app, climb).get(StatKind::Safety);
    assert!((one_s - 45.0).abs() <= 1e-3, "after 1 s: {one_s}, want 45");
    run_ticks(&mut app, 60);
    let three_s = stats_of(&app, climb).get(StatKind::Safety);
    assert!((three_s - 55.0).abs() <= 1e-3, "after 3 s: {three_s}, want 55");
    run_ticks(&mut app, 30 * 20);
    assert!((stats_of(&app, climb).get(StatKind::Safety) - 100.0).abs() <= 1e-4, "never above 100");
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
        app.world_mut().spawn((Transform2 { pos, size, layer }, ComfortSource::new(v)));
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
                    Transform2 { pos, size, layer },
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
    // Guard: the map must hold the sources, or every creature would match a zero map.
    assert!(map.read(collision_of(Layer::Ground.group()), 50, 50).abs() > 0.1, "comfort map is empty");
    for (e, (pos, size, layer)) in ents.iter().zip(creatures) {
        // Brute force: every texel of the world, kept when inside the footprint expanded by 1 and clipped.
        let r = footprint_raw(pos, size).expand(1);
        let cl = collision_of(layer.group());
        let (mut sum, mut n) = (0.0f64, 0u32);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                if x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1 {
                    sum += map.read(cl, x as u32, y as u32) as f64;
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
fn s4_starvation_rate_matches_curve_for_both_cadences() {
    const N: u32 = 10_000;
    // Death chance per sim second as a function of Satiety: 0.10 at 0 down to 0.02 at 100.
    let curve = Curve::new(&[(0.0, 0.10), (100.0, 0.02)]).expect("valid curve");
    for sat in [5.0f32, 10.0, 20.0] {
        let p = curve.sample(sat) as f64;
        for n in [1u32, 30] {
            let mut app = build_app(StatsConfig { nutrition: n, ..StatsConfig::default() });
            let rates = StatRates { starve_below: 50.0, starve_curve: curve.clone(), ..base_rates() };
            for _ in 0..N {
                app.world_mut().spawn((
                    Transform2 { pos: Vec2::new(1.0, 1.0), size: 1.0, layer: Layer::Ground },
                    full([sat, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]),
                    rates.clone(),
                    bio(),
                    Sex::Female,
                ));
            }
            // Per sim second: exposure = creatures alive at its start, deaths = Starved within it.
            let (mut deaths, mut exposure) = (0u64, 0u64);
            for _ in 0..60 {
                exposure += alive_count(app.world_mut());
                run_ticks(&mut app, 30);
                let mut rec = app.world_mut().resource_mut::<Recorder>();
                for d in rec.0.drain(..) {
                    assert_eq!(d.cause, DeathCause::Starved, "only starvation in this test");
                    deaths += 1;
                }
            }
            let phat = deaths as f64 / exposure as f64;
            let sd = (p * (1.0 - p) / exposure as f64).sqrt();
            assert!(
                (phat - p).abs() <= 4.0 * sd,
                "satiety {sat}, n {n}: observed {phat:.5} per s, curve {p:.5}, 4 sd {:.5}",
                4.0 * sd
            );
            // Starved creatures keep their Health.
            let world = app.world_mut();
            let mut q = world.query_filtered::<&Stats, With<Dead>>();
            let mut dead_seen = 0u32;
            for s in q.iter(world) {
                dead_seen += 1;
                assert_eq!(s.get(StatKind::Health), 50.0, "starved creature lost health");
            }
            assert_eq!(dead_seen as u64, deaths);
        }
    }
}

// ---- S6 Communication -----------------------------------------------------------------------------

#[test]
fn s6_lonely_males_lose_health_and_females_and_social_males_do_not() {
    let mut app = build_app(StatsConfig::default());
    let rates = StatRates { lonely_below: 30.0, lonely_health_loss: 0.5, ..base_rates() };
    let lonely_m = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 10.0, 0.0]), rates.clone(), bio(), Sex::Male);
    let lonely_f = spawn(&mut app, Vec2::new(2.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 10.0, 0.0]), rates.clone(), bio(), Sex::Female);
    let social_m = spawn(&mut app, Vec2::new(3.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 100.0, 50.0, 50.0, 0.0]), rates.clone(), bio(), Sex::Male);
    run_ticks(&mut app, 300);
    let t = 300.0 * DT as f64;
    let h = |e| stats_of(&app, e).get(StatKind::Health) as f64;
    assert!((h(lonely_m) - (100.0 - 0.5 * t)).abs() <= 1e-3, "lonely male: {}", h(lonely_m));
    assert!((h(lonely_f) - 100.0).abs() <= 1e-3, "lonely female: {}", h(lonely_f));
    assert!((h(social_m) - 100.0).abs() <= 1e-3, "social male: {}", h(social_m));
}

// ---- S7 Toilet ------------------------------------------------------------------------------------

#[test]
fn s7_toilet_fills_by_bites_stops_at_100_and_sends_nothing() {
    let mut app = build_app(StatsConfig::default());
    let rates = StatRates { toilet_fill: 0.5, toilet_per_bite: 3.0, health_regen: 0.0, ..base_rates() };
    let b = Bio { max_speed: 1.0, metabolism: 2.0, recovery: 1.0 };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]), rates.clone(), b, Sex::Female);
    run_ticks(&mut app, 300);
    let want = 0.5 * 2.0 * 10.0;
    let got = stats_of(&app, e).get(StatKind::Toilet);
    assert!((got - want).abs() <= 1e-3, "fill: got {got}, want {want}");

    // One bite: Toilet += toilet_per_bite × metabolism = 6.
    {
        let world = app.world_mut();
        let mut s = *world.get::<Stats>(e).unwrap();
        on_bite(&mut s, &rates, &b, 0.0);
        *world.get_mut::<Stats>(e).unwrap() = s;
    }
    let got = stats_of(&app, e).get(StatKind::Toilet);
    assert!((got - (want + 6.0)).abs() <= 1e-4, "bite: got {got}");
    run_ticks(&mut app, 300);
    let got = stats_of(&app, e).get(StatKind::Toilet);
    assert!((got - (want + 6.0 + want)).abs() <= 1e-3, "after bite and 10 s: got {got}");

    // At the top it stops at 100 and sends nothing.
    let rates1 = StatRates { toilet_fill: 1.0, ..base_rates() };
    let top = spawn(&mut app, Vec2::new(2.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 50.0, 50.0, 100.0, 95.0]), rates1, bio(), Sex::Female);
    run_ticks(&mut app, 600);
    assert_eq!(stats_of(&app, top).get(StatKind::Toilet), 100.0);
    assert!(app.world().resource::<Recorder>().0.is_empty(), "toilet sent a message");
}

// ---- S8 Death -------------------------------------------------------------------------------------

/// Runs 300 ticks and returns the Died messages sent in them.
fn run_300(app: &mut App) -> Vec<Died> {
    app.world_mut().resource_mut::<Recorder>().0.clear();
    run_ticks(app, 300);
    std::mem::take(&mut app.world_mut().resource_mut::<Recorder>().0)
}

#[test]
fn s8_death_is_sent_once_with_its_cause_and_stats_stop() {
    let starving = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).expect("valid curve");

    // (a) Health 0: cause Health.
    let mut app = build_app(StatsConfig::default());
    let rates = StatRates { social_decay: 0.2, ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([100.0, 100.0, 100.0, 0.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    let died = run_300(&mut app);
    assert_eq!(died.len(), 1, "health death: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Health);
    assert_eq!(died[0].entity, e);
    assert!(app.world().get::<Dead>(e).is_some(), "no Dead marker");
    let frozen = stats_of(&app, e);
    run_ticks(&mut app, 300);
    assert_eq!(stats_of(&app, e), frozen, "stats changed after death");

    // (b) Starvation success: cause Starved, Health untouched.
    let mut app = build_app(StatsConfig { nutrition: 1, ..StatsConfig::default() });
    let rates = StatRates { starve_below: 50.0, starve_curve: starving.clone(), ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([5.0, 100.0, 100.0, 50.0, 50.0, 100.0, 0.0]), rates.clone(), bio(), Sex::Female);
    let died = run_300(&mut app);
    assert_eq!(died.len(), 1, "starvation: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Starved);
    assert_eq!(stats_of(&app, e).get(StatKind::Health), 50.0);
    let frozen = stats_of(&app, e);
    run_ticks(&mut app, 300);
    assert_eq!(stats_of(&app, e), frozen, "stats changed after starvation");

    // (c) Both on the same tick: one message. Nutrition runs before Health, so the cause is Starved.
    let mut app = build_app(StatsConfig { nutrition: 1, ..StatsConfig::default() });
    let rates = StatRates { starve_below: 50.0, starve_curve: starving, ..base_rates() };
    let e = spawn(&mut app, Vec2::new(1.0, 1.0), Layer::Ground, full([5.0, 100.0, 100.0, 0.0, 50.0, 100.0, 0.0]), rates, bio(), Sex::Female);
    let died = run_300(&mut app);
    assert_eq!(died.len(), 1, "both causes: {} messages", died.len());
    assert_eq!(died[0].cause, DeathCause::Starved);
    assert_eq!(died[0].entity, e);
    assert!(app.world().get::<Dead>(e).is_some());
}
