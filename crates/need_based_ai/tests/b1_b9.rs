//! B1-B9: the bridge rules and the action timeout, in a headless App with core, maps (testkit), physics,
//! pathfinding, stats, actions, needs and this crate. Decisions are written by hand (fresh = NeedsState
//! .last_tick of the next tick) except in B7, where needs scores the creature. Time: one tick per update.

use std::time::Duration;

use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{ResMut, Resource};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ActionId, ColorMask, Curve, CorePlugin, Decision, Layer, Render, Rgba8, SimTick, Transform2, Vec2, DT};
use maps::{MapStatic, MapsPlugin, WorldSize};
use pathfinding::PathfindingPlugin;
use physics::{Dynamic, PhysicsPlugin, RigidBody};
use stats::{Bio, Died, StatKind, StatRates, Stats, StatsPlugin};


use actions::chain::{ActionChain, Order, Running, Target};
use actions::sub::Sub;
use actions::subs::drift::Drift;
use actions::ids::{ATTACK, EAT, REST, SLEEP, TOILET};
use actions::io::Outcome;

use actions::{ActionRates, ActionsPlugin};
use needs::{Advertiser, Advertisers, NeedCurves, NeedsPlugin, NeedsState};
use need_based_ai::{NeedAiConfig, NeedAiMetrics, NeedAiParams, NeedAiState, NeedBasedAiPlugin};

const TICK_NS: u64 = 33_333_334;
const WANDER: ActionId = ActionId(0);
const SOCIALIZE: ActionId = actions::ids::SOCIALIZE;
const G: Layer = Layer::Ground;

#[derive(Resource, Default)]
struct Rec {
    died: Vec<Entity>,
}

fn record(mut d: MessageReader<Died>, mut rec: ResMut<Rec>) {
    for m in d.read() {
        rec.died.push(m.entity);
    }
}

fn zero_rates() -> StatRates {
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

fn quiet_actions() -> ActionRates {
    ActionRates {
        satiety_move: 0.0,
        energy_move: 0.0,
        idle_satiety: 0.0,
        idle_energy: 0.0,
        sleep_satiety: 0.0,
        bite_energy: 0.0,
        bite_toilet: 0.0,
        poop_energy: 0.0,
        ..ActionRates::default()
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 11 })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .add_plugins(NeedsPlugin)
        .add_plugins(NeedBasedAiPlugin)
        .init_resource::<Rec>()
        .add_systems(Last, record)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// A creature: stats in StatKind order, top speed, and movable (physics body) or held in place. It carries a
/// Decision and a NeedsState, so the bridge can be fed by hand. One update attaches its chain.
fn creature(app: &mut App, pos: (f32, f32), size: f32, stats: [f32; 7], max_speed: f32, movable: bool) -> Entity {
    let mut e = app.world_mut().spawn((
        Transform2 { pos: Vec2::new(pos.0, pos.1), size, layer: G, rot: 0.0 },
        Render::new(Rgba8::rgb(200, 60, 60)),
        Stats(stats),
        Bio { max_speed, metabolism: 1.0, recovery: 1.0 },
        zero_rates(),
        quiet_actions(),
        Decision::default(),
        NeedsState::default(),
    ));
    if movable {
        e.insert((RigidBody::on(1.0, G.group()), Dynamic { inertia: 1.0, velocity: Vec2::ZERO, friction: 2.0 }));
    } else {
        e.insert(MapStatic);
    }
    let id = e.id();
    for _ in 0..3 {
        if app.world().get::<ActionChain>(id).is_some() {
            break;
        }
        app.update();
    }
    id
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

fn chain_of(app: &App, e: Entity) -> &ActionChain {
    app.world().get::<ActionChain>(e).expect("no ActionChain")
}

fn priority(app: &App, e: Entity) -> f32 {
    app.world().get::<NeedAiState>(e).expect("no NeedAiState").priority
}

fn metrics(app: &App) -> NeedAiMetrics {
    *app.world().resource::<NeedAiMetrics>()
}

/// A Decision for the bridge: `action` at `at` (colour `mask`, EMPTY for a self-action), with a score.
fn decision(action: ActionId, at: Vec2, mask: ColorMask, score: f32, forced: bool) -> Decision {
    Decision { action, target: at, target_layer: G, target_mask: mask, score, finished: false, forced }
}

/// Writes a fresh Decision: the next update is its tick, so needs' last_tick is that tick.
fn decide(app: &mut App, e: Entity, d: Decision) {
    let t = now(app) + 1;
    *app.world_mut().get_mut::<Decision>(e).expect("Decision") = d;
    app.world_mut().get_mut::<NeedsState>(e).expect("NeedsState").last_tick = t;
}

/// The colour the test creatures are painted: a target mask that finds them.
fn creature_colour() -> ColorMask {
    ColorMask::of(Rgba8::rgb(200, 60, 60))
}

fn food_mask() -> ColorMask {
    ColorMask::from_bucket(9)
}

#[test]
fn b1_idle_starts() {
    let mut app = app();
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    decide(&mut app, e, decision(EAT, Vec2::new(6.0, 3.0), food_mask(), 0.4, false));
    app.update();
    assert_eq!(chain_of(&app, e).current_action(), Some(EAT), "Eat runs that tick");
    assert!((priority(&app, e) - 0.4).abs() < 1e-6);
    assert_eq!(metrics(&app).started, 1);
}

#[test]
fn b2_same_action_is_kept() {
    let mut app = app();
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    decide(&mut app, e, decision(EAT, Vec2::new(6.0, 3.0), food_mask(), 0.6, false));
    app.update();
    let (cursor, in_step) = {
        let r = chain_of(&app, e).current.as_ref().expect("running");
        (r.cursor, r.in_step)
    };
    // The same Eat again, its target 0.5 m away: kept, not restarted.
    decide(&mut app, e, decision(EAT, Vec2::new(6.5, 3.0), food_mask(), 0.3, false));
    app.update();
    let r = chain_of(&app, e).current.as_ref().expect("still running");
    assert_eq!(r.cursor, cursor, "same step");
    assert!(r.in_step > in_step, "not restarted: the step's clock runs on");
    assert_eq!(r.order.target.map(|t| t.pos), Some(Vec2::new(6.0, 3.0)), "the order's target is the old one");
    assert!((priority(&app, e) - 0.3).abs() < 1e-6, "priority follows the new score");
    assert_eq!(metrics(&app).kept, 1);
}

#[test]
fn b3_preempt() {
    let mut app = app();
    // Eat at 0.4, margin 0.2: Rest at 0.65 forces, and Eat's step returns Canceled in that same tick.
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    decide(&mut app, e, decision(EAT, Vec2::new(6.0, 3.0), food_mask(), 0.4, false));
    app.update();
    decide(&mut app, e, decision(REST, Vec2::new(3.0, 8.0), food_mask(), 0.65, false));
    app.update();
    let ch = chain_of(&app, e);
    assert_eq!(ch.last, Some((EAT, Outcome::Canceled)), "Eat's step returned Canceled");
    assert_eq!(ch.current_action(), Some(REST), "Rest runs that tick");
    assert!((priority(&app, e) - 0.65).abs() < 1e-6);
    assert_eq!(metrics(&app).preempted, 1);
}

/// B3, drop side: Eat at 0.4, margin 0.2; Rest at 0.55 is weaker than the margin, so it is dropped and Eat runs on.
#[test]
fn b3_drop() {
    let mut app = app();
    let f = creature(&mut app, (8.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    decide(&mut app, f, decision(EAT, Vec2::new(11.0, 3.0), food_mask(), 0.4, false));
    app.update();
    decide(&mut app, f, decision(REST, Vec2::new(8.0, 8.0), food_mask(), 0.55, false));
    app.update();
    assert_eq!(chain_of(&app, f).current_action(), Some(EAT), "Eat runs on");
    assert!((priority(&app, f) - 0.4).abs() < 1e-6, "priority unchanged by a drop");
    assert_eq!(metrics(&app).dropped, 1);
}


#[test]
fn b4_forced_clears_the_queue() {
    let mut app = app();
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    decide(&mut app, e, decision(EAT, Vec2::new(6.0, 3.0), food_mask(), 0.9, false));
    app.update();
    assert!(chain_of(&app, e).current.is_some());
    // A follow-up the owner pushed earlier waits in the queue.
    app.world_mut().get_mut::<ActionChain>(e).unwrap().push(Order { action: WANDER, target: None });
    assert_eq!(chain_of(&app, e).queue.len(), 1);
    decide(&mut app, e, decision(TOILET, Vec2::new(3.0, 3.0), ColorMask::EMPTY, 0.1, true));
    app.update();
    let ch = chain_of(&app, e);
    assert_eq!(ch.current_action(), Some(TOILET), "the forced Toilet runs");
    assert!(ch.queue.is_empty(), "queue empty");
    assert!((priority(&app, e) - 0.1).abs() < 1e-6);
    assert_eq!(metrics(&app).forced, 1);
}

#[test]
fn b5_a_follow_up_counts_as_running() {
    let mut app = app();
    let pike = creature(&mut app, (4.0, 4.0), 3.0, [20.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 2.0, true);
    decide(&mut app, pike, decision(ATTACK, Vec2::new(10.0, 4.0), creature_colour(), 0.7, false));
    app.update();
    assert_eq!(chain_of(&app, pike).current_action(), Some(ATTACK));

    // Attack hands over to its own follow-up, Eat on the corpse: put that running Eat on the chain by hand.
    let corpse = Vec2::new(10.0, 4.0);
    {
        let mut ch = app.world_mut().get_mut::<ActionChain>(pike).unwrap();
        let steps = [Sub::Idle { left: None, drift: Drift::NEW }].into_iter().collect();
        ch.current = Some(Running { order: Order { action: EAT, target: Some(Target { pos: corpse, layer: G, mask: ColorMask::EMPTY }) }, steps, cursor: 0, in_step: 0.0, ticks: 0 });
        ch.last = Some((ATTACK, Outcome::Success));
    }

    // A fresh Eat at 0.3 is kept: the same running action, its clock runs on, not restarted.
    decide(&mut app, pike, decision(EAT, corpse, food_mask(), 0.3, false));
    app.update();
    let r = chain_of(&app, pike).current.as_ref().expect("Eat still running");
    assert_eq!(r.order.action, EAT);
    assert!(r.in_step > 0.0, "not restarted: the clock runs on");
    assert!((priority(&app, pike) - 0.3).abs() < 1e-6);
    assert_eq!(metrics(&app).kept, 1);
}

#[test]
fn b6_a_met_need_lets_go() {
    let mut app = app();
    // Eat's score falls as Satiety rises. Socialize at 0.35 takes over only once Eat's priority is 0.15 or less
    // (margin 0.2): one creature still at 0.2, one already at 0.14 (0.15 itself sits on the line, within float rounding).
    let hungry = creature(&mut app, (3.0, 3.0), 1.0, [80.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    let fed = creature(&mut app, (3.0, 9.0), 1.0, [85.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    for (e, p) in [(hungry, 0.2), (fed, 0.14)] {
        let y = app.world().get::<Transform2>(e).unwrap().pos.y;
        decide(&mut app, e, decision(EAT, Vec2::new(6.0, y), food_mask(), p, false));
    }
    app.update();
    assert_eq!(chain_of(&app, hungry).current_action(), Some(EAT));
    assert_eq!(chain_of(&app, fed).current_action(), Some(EAT));
    for e in [hungry, fed] {
        decide(&mut app, e, decision(SOCIALIZE, Vec2::new(12.0, 6.0), creature_colour(), 0.35, false));
    }
    app.update();
    assert_eq!(chain_of(&app, hungry).current_action(), Some(EAT), "0.35 - 0.2 < margin: Eat keeps running");
    assert_eq!(chain_of(&app, fed).current_action(), Some(SOCIALIZE), "0.35 - 0.14 >= margin: Socialize preempts");
}

#[test]
fn b7_running_dry_hands_over_within_a_tick() {
    let mut app = app();
    let e = creature(&mut app, (12.0, 8.0), 1.0, [50.0, 100.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    let sleep = [Advertiser {
        look_for: None,
        action: SLEEP,
        deltas: [(StatKind::Energy, 60.0)].into_iter().collect(),
        atten: 0.0,
        full_count: 0,
        force_at: None,
    }];
    app.world_mut().entity_mut(e).insert((
        Advertisers(sleep.into_iter().collect()),
        NeedCurves([Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::linear()]),
    ));
    // A Wander that ends on its next frame, nothing queued behind it.
    {
        let mut ch = app.world_mut().get_mut::<ActionChain>(e).unwrap();
        let steps = [Sub::Idle { left: Some(DT), drift: Drift::NEW }].into_iter().collect();
        ch.queue.clear();
        ch.current = Some(Running { order: Order { action: WANDER, target: None }, steps, cursor: 0, in_step: 0.0, ticks: 0 });
    }
    app.update();
    assert!(chain_of(&app, e).is_idle(), "the Wander ended");
    let dry_tick = now(&app);
    assert!(app.world().get::<Decision>(e).unwrap().finished, "finished set on the tick it ran dry");

    // Energy drops: the next tick needs scores again (finished asked for it) and the bridge starts Sleep.
    app.world_mut().get_mut::<Stats>(e).unwrap().0[StatKind::Energy.index()] = 20.0;
    app.update();
    assert_eq!(app.world().get::<NeedsState>(e).unwrap().last_tick, dry_tick + 1, "scored on the next tick");
    assert_eq!(chain_of(&app, e).current_action(), Some(SLEEP), "the new action starts that tick");
}

#[test]
fn b8_margin_per_creature() {
    let mut app = app();
    // Two creatures, same chain: the config margin (0.2) drops a +0.15 challenger; a margin of 0.1 preempts it.
    let plain = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    let keen = creature(&mut app, (9.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    app.world_mut().entity_mut(keen).insert(NeedAiParams { cancel_margin: 0.1 });
    for e in [plain, keen] {
        let x = e_x(&app, e);
        decide(&mut app, e, decision(EAT, Vec2::new(x + 3.0, 3.0), food_mask(), 0.4, false));
    }
    app.update();
    for e in [plain, keen] {
        let x = e_x(&app, e);
        decide(&mut app, e, decision(REST, Vec2::new(x, 8.0), food_mask(), 0.55, false));
    }
    app.update();
    assert_eq!(chain_of(&app, plain).current_action(), Some(EAT), "0.15 < 0.2: dropped");
    assert_eq!(chain_of(&app, keen).current_action(), Some(REST), "0.15 >= 0.1: preempts");
}

fn e_x(app: &App, e: Entity) -> f32 {
    app.world().get::<Transform2>(e).unwrap().pos.x
}

#[test]
fn b9_action_timeout() {
    let mut app = app();
    // The timeout cut to 2 ticks. Sleep that never gains: ordered on tick t0, kept on t0 + 1, cancelled on t0 + 2,
    // counted from the order, not from the Keep.
    app.world_mut().resource_mut::<NeedAiConfig>().action_timeout = 2.0 * DT;
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    app.world_mut().entity_mut(e).insert(ActionRates { sleep_gain: 0.0, ..quiet_actions() });
    decide(&mut app, e, decision(SLEEP, Vec2::new(3.0, 3.0), ColorMask::EMPTY, 0.5, false));
    app.update();
    assert_eq!(chain_of(&app, e).current_action(), Some(SLEEP));

    decide(&mut app, e, decision(SLEEP, Vec2::new(3.0, 3.0), ColorMask::EMPTY, 0.4, false));
    app.update();
    assert_eq!(metrics(&app).kept, 1, "the Keep");
    assert_eq!(metrics(&app).timed_out, 0, "not yet");

    app.update();
    assert_eq!(metrics(&app).timed_out, 1, "timed out 2 ticks after the order");
    assert!(chain_of(&app, e).is_idle());
    assert_eq!(chain_of(&app, e).last, Some((SLEEP, Outcome::Canceled)));
    assert!(app.world().get::<Decision>(e).unwrap().finished, "the chain ran dry: finished is set");
}

/// B10: a failure the chain reports (`fails`) is moved into the creature's FailedTargets once (the list is drained),
/// until now + fail_memory_s; the same tick's later re-run adds nothing.
#[test]
fn b10_chain_fail_lands_in_failed_targets_once() {
    let mut app = app();
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    let at = Vec2::new(6.0, 3.0);
    app.world_mut().entity_mut(e).insert(needs::FailedTargets::default());
    app.world_mut().get_mut::<ActionChain>(e).unwrap().fails.push((EAT, Target { pos: at, layer: G, mask: food_mask() }));
    app.update();
    let t = now(&app);
    let f = app.world().get::<needs::FailedTargets>(e).unwrap();
    assert_eq!(f.0.len(), 1);
    assert_eq!((f.0[0].action, f.0[0].mask, f.0[0].pos), (EAT, food_mask(), at));
    assert_eq!(f.0[0].until_tick, t + (needs::NeedsConfig::default().fail_memory_s / DT).round() as u64);
    assert!(chain_of(&app, e).fails.is_empty(), "drained");
    app.update();
    assert_eq!(app.world().get::<needs::FailedTargets>(e).unwrap().0.len(), 1, "recorded once");
}

/// B11: an action cancelled by the action timeout is remembered with its target; a preempt is not.
#[test]
fn b11_timeout_cancel_is_remembered() {
    let mut app = app();
    app.world_mut().resource_mut::<NeedAiConfig>().action_timeout = 1.0 * DT;
    let e = creature(&mut app, (3.0, 3.0), 1.0, [50.0; 7], 1.0, true);
    app.world_mut().entity_mut(e).insert(needs::FailedTargets::default());
    decide(&mut app, e, decision(EAT, Vec2::new(6.0, 3.0), food_mask(), 0.4, false));
    app.update();
    assert!(app.world().get::<needs::FailedTargets>(e).unwrap().0.is_empty());
    app.update();
    app.update();
    let f = app.world().get::<needs::FailedTargets>(e).unwrap();
    assert_eq!(f.0.len(), 1, "timed out once");
    assert_eq!((f.0[0].action, f.0[0].mask), (EAT, food_mask()));
}
