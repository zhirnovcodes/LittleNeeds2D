//! Headless full loop: creatures with needs scoring, the bridge and the action chains, plus food dots. Nothing
//! orders the creatures by hand: the bridge decides. JSON lines only, one per 10 sim s.
//! cargo run -p need_based_ai --release --example run -- --creatures 150 --seconds 60

use std::time::Duration;

use actions::ids::{EAT, SLEEP, SOCIALIZE, TOILET};
use actions::{ActionRates, ActionsPlugin};
use bevy_app::{App, FixedUpdate, Last};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Commands, IntoScheduleConfigs, Query, Res, ResMut, Resource, With};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    ActionId, ColorRange, CorePlugin, Curve, Decision, HueSpan, Layer, LayerGroup, Render, Rgba8, SimTick, TickSet, Transform2,
    Vec2, DT, TICK_HZ,
};
use maps::{Edible, MapsPlugin, WorldSize};
use need_based_ai::{NeedAiMetrics, NeedAiState, NeedBasedAiPlugin};
use needs::{Advertiser, Advertisers, LookFor, NeedCurves, NeedsPlugin, NeedsState};
use pathfinding::PathfindingPlugin;
use physics::{Dynamic, PhysicsPlugin, RigidBody};
use stats::{Bio, DeathCause, Died, StatKind, StatRates, Stats, StatsPlugin};
use vision::{Groups, NearSightedVision, VisionPlugin};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 21;
const PRINT_EVERY_S: u64 = 10;
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
/// Food dots per sim second, and their nutrition.
const FOOD_RATE: f32 = 2.0;
const FOOD_NUTRITION: f32 = 30.0;
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const GRAZER: Rgba8 = Rgba8::rgb(220, 200, 60);

fn algae_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 445, max: 640 }), val_min: 64, val_max: 255, include_grey: false }
}
fn grazer_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 220, max: 438 }), val_min: 192, val_max: 255, include_grey: false }
}

fn adv(look: Option<ColorRange>, action: ActionId, deltas: &[(StatKind, f32)], atten: f32, force: Option<f32>) -> Advertiser {
    Advertiser {
        look_for: look.map(|color| LookFor { color, group: LayerGroup::Lower }),
        action,
        deltas: deltas.iter().copied().collect(),
        atten,
        full_count: 4,
        force_at: force,
    }
}

/// Grazers: eat algae, gather with their own colour, sleep and poop when they must.
fn advertisers() -> Advertisers {
    Advertisers(
        [
            adv(Some(algae_range()), EAT, &[(StatKind::Satiety, 40.0), (StatKind::Toilet, 5.0)], 4.0, None),
            adv(Some(grazer_range()), SOCIALIZE, &[(StatKind::Social, 40.0)], 4.0, None),
            adv(None, SLEEP, &[(StatKind::Energy, 60.0)], 0.0, Some(0.9)),
            adv(None, TOILET, &[(StatKind::Toilet, -100.0)], 0.0, Some(0.95)),
        ]
        .into_iter()
        .collect(),
    )
}

fn curves() -> NeedCurves {
    let rising = Curve::new(&[(0.0, 0.0), (25.0, 0.0625), (50.0, 0.25), (75.0, 0.5625), (100.0, 1.0)]).expect("curve");
    NeedCurves([Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), rising])
}

fn parse_args() -> (u32, u64) {
    let (mut creatures, mut seconds) = (150u32, 60u64);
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

/// Spreads the starting stats and positions from a seed. The sim is not deterministic; this only spreads
/// the example's starting values.
fn unit(state: &mut u64) -> f32 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((*state >> 33) as f32) / (1u64 << 31) as f32
}

/// Social decays and Toilet fills, so every need comes round; no starvation, no regen.
fn stat_rates() -> StatRates {
    StatRates {
        safety_recover: 0.0,
        social_decay: 1.0,
        toilet_fill: 0.5,
        toilet_per_bite: 0.0,
        health_regen: 0.0,
        starve_below: 0.0,
        starve_curve: Curve::linear(),
        lonely_below: 0.0,
        lonely_health_loss: 0.0,
    }
}

#[derive(Resource, Default)]
struct Totals {
    health: u32,
    starved: u32,
    window_health: u32,
    window_starved: u32,
    ms_sum: f64,
    ticks: u64,
    /// Verdict counts summed over the window: started, kept, preempted, forced, dropped, timed out.
    verdicts: [u32; 6],
}

#[derive(Resource)]
struct FoodState {
    clock: f32,
    rng: u64,
}

/// Spawns food dots at FOOD_RATE per sim second, at spots drawn from the example's seed.
fn food_system(mut commands: Commands, mut food: ResMut<FoodState>) {
    food.clock += FOOD_RATE * DT;
    while food.clock >= 1.0 {
        food.clock -= 1.0;
        let pos = Vec2::new(unit(&mut food.rng) * WORLD_W_M, unit(&mut food.rng) * WORLD_H_M);
        commands.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ALGAE), Edible { nutrition: FOOD_NUTRITION }));
    }
}

fn record_deaths(mut died: MessageReader<Died>, mut totals: ResMut<Totals>) {
    for m in died.read() {
        match m.cause {
            DeathCause::Health => {
                totals.health += 1;
                totals.window_health += 1;
            }
            DeathCause::Starved => {
                totals.starved += 1;
                totals.window_starved += 1;
            }
        }
    }
}

/// Once per PRINT_EVERY_S sim s: one JSON line. Bridge timing is the mean of the tick values in the window.
fn print_system(
    tick: Res<SimTick>,
    metrics: Res<NeedAiMetrics>,
    alive: Query<(), With<NeedAiState>>,
    mut totals: ResMut<Totals>,
) {
    totals.ms_sum += metrics.ms;
    totals.ticks += 1;
    let m = &*metrics;
    for (k, v) in [m.started, m.kept, m.preempted, m.forced, m.dropped, m.timed_out].into_iter().enumerate() {
        totals.verdicts[k] += v;
    }
    let every = PRINT_EVERY_S * TICK_HZ as u64;
    if tick.0 == 0 || tick.0 % every != 0 {
        return;
    }
    let ms = totals.ms_sum / totals.ticks.max(1) as f64;
    println!(
        "{{\"sim_s\":{},\"alive\":{},\"deaths_health\":{},\"deaths_starved\":{},\"deaths_total\":{},\"bridge_ms_per_tick\":{:.4},\"started\":{},\"kept\":{},\"preempted\":{},\"forced\":{},\"dropped\":{},\"timed_out\":{}}}",
        tick.0 / TICK_HZ as u64,
        alive.iter().count(),
        totals.window_health,
        totals.window_starved,
        totals.health + totals.starved,
        ms,
        totals.verdicts[0],
        totals.verdicts[1],
        totals.verdicts[2],
        totals.verdicts[3],
        totals.verdicts[4],
        totals.verdicts[5],
    );
    totals.verdicts = [0; 6];
    totals.window_health = 0;
    totals.window_starved = 0;
    totals.ms_sum = 0.0;
    totals.ticks = 0;
}

fn main() {
    let (creatures, seconds) = parse_args();
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(VisionPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .add_plugins(NeedsPlugin)
        .add_plugins(NeedBasedAiPlugin)
        .init_resource::<Totals>()
        .insert_resource(FoodState { clock: 0.0, rng: 0x9e37_79b9_7f4a_7c15 ^ SEED })
        .add_systems(FixedUpdate, food_system.in_set(TickSet::Behaviour))
        .add_systems(Last, (record_deaths, print_system).chain())
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));

    let mut rng = SEED.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1;
    for _ in 0..creatures {
        let pos = Vec2::new(unit(&mut rng) * WORLD_W_M, unit(&mut rng) * WORLD_H_M);
        let stats = [
            20.0 + 60.0 * unit(&mut rng),
            40.0 + 60.0 * unit(&mut rng),
            40.0 + 60.0 * unit(&mut rng),
            100.0,
            40.0 + 60.0 * unit(&mut rng),
            40.0 + 60.0 * unit(&mut rng),
            10.0 * unit(&mut rng),
        ];
        app.world_mut().spawn((
            Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(GRAZER),
            Stats(stats),
            Bio { max_speed: 1.5 + unit(&mut rng), metabolism: 1.0, recovery: 1.0 },
            stat_rates(),
            ActionRates::default(),
            Decision::default(),
            NeedsState { rescore: true, ..Default::default() },
            advertisers(),
            curves(),
            NearSightedVision { range: 30, groups: Groups::Both },
            RigidBody::on(1.0, Layer::Ground.group()),
            Dynamic { inertia: 1.0, velocity: Vec2::ZERO, friction: 2.0 },
        ));
    }

    // Run until the sim clock reaches the end (the first update advances no time).
    let end = seconds * TICK_HZ as u64;
    while app.world().resource::<SimTick>().0 < end {
        app.update();
    }
}
