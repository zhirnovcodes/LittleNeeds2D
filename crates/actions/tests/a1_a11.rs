//! A1-A15. A1 is unit tests on the pure sub-actions; the rest are headless Apps with core, maps (testkit),
//! physics, pathfinding, stats and actions. Orders go through the chain calls. Time: ManualDuration, one
//! tick per update (as stats' tests).

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::{App, FixedUpdate, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Query, Res, ResMut, Resource};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ActionId, ColorMask, Curve, CorePlugin, Decision, IVec2, Layer, Render, Rgba8, SimRng, SimTick, Transform2, Vec2, DT};
use maps::{CollisionLayer, CollisionMask, ColorMap, Edible, MapStatic, MapsPlugin, NutritionMap, WorldSize};
use pathfinding::{Path, PathStatus, PathfindingPlugin};
use physics::scenario::spawn_rock;
use physics::{Dynamic, MoveIntent, PhysicsPlugin, RigidBody};
use stats::{Bio, Died, StatKind, StatRates, Stats, StatsPlugin};

use actions::bite::{Bite, Gathered, SpawnKind, SpawnRequest};
use actions::chain::{ActionChain, Order, Running, Target, MAX_STEPS};
use actions::ids::{ATTACK, EAT, FLEE, IDLE, SLEEP, SOCIALIZE, TOILET};
use actions::io::{ActionInput, FailCode, Outcome, StepState};
use actions::sub::{Gait, Goal, Sub};
use actions::{ActionRates, ActionSet, ActionsConfig, ActionsMetrics, ActionsPlugin, BiteMap};

const TICK_NS: u64 = 33_333_334;
const WANDER: ActionId = ActionId(0);
const G: Layer = Layer::Ground;

// ---- shared helpers -----------------------------------------------------------------------------

#[derive(Resource, Default)]
struct Rec {
    died: Vec<Died>,
    spawns: Vec<SpawnRequest>,
}

fn record(mut d: MessageReader<Died>, mut s: MessageReader<SpawnRequest>, mut rec: ResMut<Rec>) {
    for m in d.read() {
        rec.died.push(*m);
    }
    for m in s.read() {
        rec.spawns.push(*m);
    }
}

/// Bites to inject this tick, as (biter, bite). The biter's chain carries the bite as its own (my_bite).
#[derive(Resource, Default)]
struct Inject(Vec<(Option<Entity>, Bite)>);

/// After Run, before Stamp: a test stands in for the biters' Eat and Attack.
fn inject(mut inj: ResMut<Inject>, gathered: Res<Gathered>, mut q: Query<&mut ActionChain>) {
    for (who, b) in inj.0.drain(..) {
        if let Some(e) = who {
            if let Ok(mut c) = q.get_mut(e) {
                c.my_bite = Some(b);
            }
        }
        gathered.bites.scope(|v| v.push(b));
    }
}

/// No effort and no passive stat change: only the actions' own effects show.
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
        .add_plugins(CorePlugin { seed: 5 })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0 })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .init_resource::<Rec>()
        .init_resource::<Inject>()
        .add_systems(Last, record)
        .add_systems(FixedUpdate, inject.after(ActionSet::Run).before(ActionSet::Stamp))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// A creature: its stats in StatKind order, its top speed, and whether it moves (physics body) or is held
/// in place (MapStatic). One update follows the spawn so the chain is attached before any order.
fn creature(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, stats: [f32; 7], max_speed: f32, movable: bool) -> Entity {
    let mut e = app.world_mut().spawn((
        Transform2 { pos: Vec2::new(pos.0, pos.1), size, layer },
        Render::new(Rgba8::rgb(200, 60, 60)),
        Stats(stats),
        Bio { max_speed, metabolism: 1.0, recovery: 1.0 },
        zero_rates(),
        quiet_actions(),
    ));
    if movable {
        e.insert((RigidBody::on(1.0, layer.group()), Dynamic { inertia: 1.0, velocity: Vec2::ZERO, friction: 2.0 }));
    } else {
        e.insert(MapStatic);
    }
    let id = e.id();
    // The first ticks attach the chain (Commands); run until it is there.
    for _ in 0..5 {
        if app.world().get::<ActionChain>(id).is_some() {
            break;
        }
        app.update();
    }
    id
}

fn food(app: &mut App, pos: (f32, f32), nutrition: f32) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos: Vec2::new(pos.0, pos.1), size: 1.0, layer: G }, Edible { nutrition }))
        .id()
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

fn run_ticks(app: &mut App, n: u64) {
    let target = now(app) + n;
    while now(app) < target {
        app.update();
    }
}

/// Runs until `done` holds after a tick, at most `max` ticks. Returns whether it held.
fn run_until(app: &mut App, max: u64, mut done: impl FnMut(&App) -> bool) -> bool {
    for _ in 0..max {
        app.update();
        if done(app) {
            return true;
        }
    }
    false
}

fn chain_of(app: &App, e: Entity) -> &ActionChain {
    app.world().get::<ActionChain>(e).expect("no ActionChain")
}

fn pos_of(app: &App, e: Entity) -> Vec2 {
    app.world().get::<Transform2>(e).expect("no Transform2").pos
}

fn stat(app: &App, e: Entity, k: StatKind) -> f32 {
    app.world().get::<Stats>(e).expect("no Stats").get(k)
}

fn order(action: ActionId, at: Option<Vec2>) -> Order {
    Order { action, target: at.map(|p| Target { pos: p, layer: G, mask: ColorMask::EMPTY }) }
}

fn push(app: &mut App, e: Entity, o: Order) -> bool {
    app.world_mut().get_mut::<ActionChain>(e).expect("no ActionChain").push(o)
}

fn force(app: &mut App, e: Entity, o: Order) {
    app.world_mut().get_mut::<ActionChain>(e).expect("no ActionChain").force(o);
}

fn intent(app: &App, e: Entity) -> MoveIntent {
    *app.world().get::<MoveIntent>(e).expect("no MoveIntent")
}

fn metrics(app: &App) -> ActionsMetrics {
    *app.world().resource::<ActionsMetrics>()
}

// ---- A1: pure sub-actions -----------------------------------------------------------------------

/// Everything a hand-built ActionInput borrows.
struct Fx {
    food: NutritionMap,
    color: ColorMap,
    stats: Stats,
    bio: Bio,
    rates: ActionRates,
    cfg: ActionsConfig,
    ws: WorldSize,
}

impl Fx {
    fn new(stats: [f32; 7]) -> Self {
        let ws = WorldSize::V0;
        Self {
            food: NutritionMap::new(ws),
            color: ColorMap::new(ws),
            stats: Stats(stats),
            bio: Bio { max_speed: 1.0, metabolism: 1.0, recovery: 1.0 },
            rates: ActionRates::default(),
            cfg: ActionsConfig::default(),
            ws,
        }
    }

    fn input<'a>(&'a self, path: &'a Path, pos: Vec2, target: Option<Vec2>, in_step: f32) -> ActionInput<'a> {
        ActionInput {
            me: Entity::from_raw_u32(1).expect("entity"),
            pos,
            size: 1.0,
            layer: G,
            target: target.map(|p| Target { pos: p, layer: G, mask: ColorMask::EMPTY }),
            stats: &self.stats,
            bio: &self.bio,
            rates: &self.rates,
            cfg: &self.cfg,
            in_step,
            cancel: false,
            track_due: false,
            path,
            food: &self.food,
            color: &self.color,
            world: self.ws,
        }
    }
}

fn path_with(status: PathStatus, nodes: &[Vec2]) -> Path {
    let mut v = ArrayVec::new();
    for n in nodes {
        v.push(*n);
    }
    // The goal the PathTo tests use (6, 2): a route counts only for its own goal.
    Path { nodes: v, cursor: 0, status, goal: Vec2::new(6.0, 2.0), partial: false }
}

fn empty_path() -> Path {
    path_with(PathStatus::Queued, &[])
}

#[test]
fn a1_move_to_target_random_and_away() {
    let fx = Fx::new([50.0; 7]);
    let path = empty_path();
    let mut rng = SimRng::from_seed(3);
    let start = Vec2::new(12.0, 5.0);
    let target = Vec2::new(16.0, 5.0);

    // Target: walk speed 0.4 (walk_frac 0.4 x max 1.0), Running until arrival.
    let mut s = Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO };
    let o = s.enable(&fx.input(&path, start, Some(target), 0.0), &mut rng);
    assert_eq!(o.state, StepState::Running);
    assert_eq!(o.move_to.map(|m| (m.target, m.speed)), Some((target, 0.4)));
    let o = s.update(&fx.input(&path, start, Some(target), DT));
    assert_eq!(o.state, StepState::Running);
    assert!((o.move_to.unwrap().speed - 0.4).abs() < 1e-6);
    let o = s.update(&fx.input(&path, target, Some(target), DT));
    assert_eq!(o.state, StepState::Success, "arrived");

    // No time limit inside the sub-action: a step that runs long is skipped by the chain (A15), not failed.
    let mut t = Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO };
    t.enable(&fx.input(&path, start, Some(target), 0.0), &mut rng);
    let o = t.update(&fx.input(&path, start, Some(target), 1000.0));
    assert_eq!(o.state, StepState::Running);

    // Cancel token: Canceled at once, standing still.
    let mut c = Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO };
    c.enable(&fx.input(&path, start, Some(target), 0.0), &mut rng);
    let mut ci = fx.input(&path, start, Some(target), DT);
    ci.cancel = true;
    let o = c.update(&ci);
    assert_eq!(o.state, StepState::Canceled);
    assert_eq!(o.move_to.map(|m| m.speed), Some(0.0));

    // No target: Gone.
    let mut n = Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO };
    assert_eq!(n.enable(&fx.input(&path, start, None, 0.0), &mut rng).state, StepState::Fail(FailCode::Gone));

    // Disable stops at the creature's position.
    let o = t.disable(&fx.input(&path, start, Some(target), 0.0));
    assert_eq!(o.move_to.map(|m| (m.target, m.speed)), Some((start, 0.0)));

    // Random: within the radius, inside the world.
    for _ in 0..200 {
        let mut r = Sub::MoveTo { goal: Goal::Random { radius: 4.0 }, gait: Gait::Walk, point: Vec2::ZERO };
        r.enable(&fx.input(&path, start, None, 0.0), &mut rng);
        if let Sub::MoveTo { point, .. } = r {
            assert!(point.distance(start) <= 4.0 + 1e-4);
            assert!(point.x >= 0.0 && point.y >= 0.0 && point.x <= 25.6 && point.y <= 16.0);
        }
    }

    // Away: 6 m from the start, farther from the target than the start.
    let mut a = Sub::MoveTo { goal: Goal::Away { dist: 6.0 }, gait: Gait::Run, point: Vec2::ZERO };
    let o = a.enable(&fx.input(&path, start, Some(target), 0.0), &mut rng);
    assert_eq!(o.state, StepState::Running);
    if let Sub::MoveTo { point, .. } = a {
        assert!((point.distance(start) - 6.0).abs() < 1e-3, "away point at 6 m");
        assert!(point.distance(target) > start.distance(target));
    }
    let mut a2 = Sub::MoveTo { goal: Goal::Away { dist: 6.0 }, gait: Gait::Run, point: Vec2::ZERO };
    assert_eq!(a2.enable(&fx.input(&path, start, None, 0.0), &mut rng).state, StepState::Fail(FailCode::Gone));
}

#[test]
fn a1_path_to() {
    let fx = Fx::new([50.0; 7]);
    let start = Vec2::new(2.0, 2.0);
    let goal = Vec2::new(6.0, 2.0);
    let mut rng = SimRng::from_seed(1);
    let queued = empty_path();
    let mut s = Sub::PathTo { point: Vec2::ZERO };
    let o = s.enable(&fx.input(&queued, start, Some(goal), 0.0), &mut rng);
    assert_eq!(o.path_goal, Some(goal));
    assert_eq!(o.state, StepState::Running);

    let o = s.update(&fx.input(&queued, start, Some(goal), DT));
    assert_eq!(o.state, StepState::Running);
    assert_eq!(o.move_to.map(|m| m.speed), Some(0.0), "stands still while queued");

    let node = Vec2::new(3.0, 2.0);
    let ready = path_with(PathStatus::Ready, &[node, goal]);
    let o = s.update(&fx.input(&ready, start, Some(goal), DT));
    assert_eq!(o.move_to.map(|m| (m.target, m.speed)), Some((node, 0.4)));

    let o = s.update(&fx.input(&path_with(PathStatus::Failed, &[]), start, Some(goal), DT));
    assert_eq!(o.state, StepState::Fail(FailCode::NoPath));
    let o = s.update(&fx.input(&path_with(PathStatus::Arrived, &[]), start, Some(goal), DT));
    assert_eq!(o.state, StepState::Success);
    let o = s.update(&fx.input(&queued, goal, Some(goal), DT));
    assert_eq!(o.state, StepState::Success, "within arrive of the target");
    let o = s.enable(&fx.input(&queued, start, None, 0.0), &mut rng);
    assert_eq!(o.state, StepState::Fail(FailCode::Gone));
}

#[test]
fn a1_bite() {
    let mut fx = Fx::new([50.0; 7]);
    let path = empty_path();
    let cell = Vec2::new(0.55, 0.55); // texel (5, 5)
    let near = Vec2::new(0.6, 0.6);
    let mut rng = SimRng::from_seed(1);

    // Enable holds still.
    let mut b = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: false };
    let o = b.enable(&fx.input(&path, near, Some(cell), 0.0), &mut rng);
    assert_eq!(o.move_to.map(|m| m.speed), Some(0.0));

    // Empty cell before the first bite: Gone, no signal.
    let o = b.update(&fx.input(&path, near, Some(cell), DT));
    assert_eq!(o.state, StepState::Fail(FailCode::Gone));
    assert!(o.bite.is_none());

    // Food there: the first update bites at once, the next not until the interval has passed.
    fx.food.layers[0].set(5, 5, 100.0);
    let mut b = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: false };
    b.enable(&fx.input(&path, near, Some(cell), 0.0), &mut rng);
    let o = b.update(&fx.input(&path, near, Some(cell), DT));
    let bite = o.bite.expect("first bite");
    assert_eq!(bite.power, fx.rates.bite_power);
    assert_eq!(bite.size, fx.rates.bite_size);
    assert_eq!(bite.cell, IVec2::new(5, 5));
    let o = b.update(&fx.input(&path, near, Some(cell), DT));
    assert!(o.bite.is_none(), "no bite within the interval");
    if let Sub::Bite { bites_left, done, .. } = b {
        assert_eq!((bites_left, done), (2, 1));
    }

    // Out of reach.
    let mut u = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: false };
    let o = u.update(&fx.input(&path, Vec2::new(4.0, 4.0), Some(cell), DT));
    assert_eq!(o.state, StepState::Fail(FailCode::Unreachable));

    // Eat stops at full Satiety, before any bite.
    let fed = Fx::new([96.0, 50.0, 50.0, 50.0, 50.0, 50.0, 0.0]);
    let mut f = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: false };
    let o = f.update(&fed.input(&path, near, Some(cell), DT));
    assert_eq!(o.state, StepState::Success);
    assert!(o.bite.is_none());

    // Attack on a cell with nothing on the layer: Gone.
    let mut at = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: true };
    let o = at.update(&fx.input(&path, near, Some(cell), DT));
    assert_eq!(o.state, StepState::Fail(FailCode::Gone));

    // Attack after a bite, colour gone: Success with Eat on the same cell next.
    let mut at = Sub::Bite { bites_left: 3, done: 1, next_in: 0.5, attack: true };
    let o = at.update(&fx.input(&path, near, Some(cell), DT));
    assert_eq!(o.state, StepState::Success);
    assert_eq!(o.next.map(|n| n.action), Some(EAT));
    assert_eq!(o.next.and_then(|n| n.target).map(|t| t.pos), Some(cell));
}

#[test]
fn a1_sleep_intercourse_drop_idle() {
    let fx = Fx::new([50.0, 50.0, 50.0, 50.0, 50.0, 50.0, 0.0]);
    let path = empty_path();
    let p = Vec2::new(3.0, 3.0);

    // Sleep: rate = sleep_gain x (0.5 + Comfort / 100); Success at the target; the disable clears it.
    let mut s = Sub::Sleep { until_energy: 90.0 };
    let o = s.update(&fx.input(&path, p, None, DT));
    assert_eq!(o.state, StepState::Running);
    assert!((o.stat_rate[StatKind::Energy.index()] - fx.rates.sleep_gain).abs() < 1e-5);
    let rich = Fx::new([50.0, 95.0, 50.0, 50.0, 50.0, 50.0, 0.0]);
    assert_eq!(s.update(&rich.input(&path, p, None, DT)).state, StepState::Success);
    assert_eq!(s.disable(&fx.input(&path, p, None, 0.0)).stat_rate, [0.0; 7]);

    // Intercourse: Social rate = social_gain; Success at the target. Default rates never spray.
    let mut h = Sub::Intercourse { until_social: 90.0, next_spray: 0.0 };
    let o = h.update(&fx.input(&path, p, None, DT));
    assert!((o.stat_rate[StatKind::Social.index()] - fx.rates.social_gain).abs() < 1e-5);
    let social_full = Fx::new([50.0, 50.0, 50.0, 50.0, 50.0, 95.0, 0.0]);
    assert_eq!(h.update(&social_full.input(&path, p, None, DT)).state, StepState::Success);

    // DropPoop: Running for 29 updates, then one Poop request at the position and Toilet -100.
    let mut d = Sub::DropPoop { left: 1.0 };
    for k in 0..30 {
        let o = d.update(&fx.input(&path, p, None, k as f32 * DT));
        if k < 29 {
            assert_eq!(o.state, StepState::Running, "update {k}");
            assert!(o.spawn.is_none());
        } else {
            assert_eq!(o.state, StepState::Success);
            let sp = o.spawn.expect("poop");
            assert_eq!((sp.kind, sp.pos, sp.layer), (SpawnKind::Poop, p, Layer::Ground));
            assert_eq!(sp.parent, Entity::from_raw_u32(1).unwrap());
            assert_eq!(o.stat_once[StatKind::Toilet.index()], -100.0);
        }
    }

    // Idle: None stands on; Some(1 s) ends on the 30th update.
    let mut i = Sub::Idle { left: None };
    for _ in 0..1000 {
        assert_eq!(i.update(&fx.input(&path, p, None, 0.0)).state, StepState::Running);
    }
    let mut i = Sub::Idle { left: Some(1.0) };
    for k in 0..30 {
        let st = i.update(&fx.input(&path, p, None, 0.0)).state;
        assert_eq!(st == StepState::Success, k == 29, "idle update {k}");
    }
}

// ---- A2 - A11: headless Apps --------------------------------------------------------------------

#[test]
fn a2_eat_chain_behind_a_rock() {
    let mut app = app();
    spawn_rock(app.world_mut(), Vec2::new(4.5, 2.0), 20.0, CollisionMask::GROUND);
    // Max speed 2.5: the walk round the rock (PathTo, 15 s) and the last 2 m (MoveTo, 5 s) fit their step limits.
    let c = creature(&mut app, (2.0, 2.0), 1.0, G, [20.0, 100.0, 100.0, 100.0, 50.0, 50.0, 0.0], 2.5, true);
    let f = food(&mut app, (7.0, 2.0), 100.0);
    assert!(push(&mut app, c, order(EAT, Some(Vec2::new(7.0, 2.0)))));

    let done = run_until(&mut app, 4000, |a| chain_of(a, c).is_idle());
    assert!(done, "the Eat chain never ended");
    assert!(stat(&app, c, StatKind::Satiety) >= 95.0, "satiety {} last {:?} pos {:?}", stat(&app, c, StatKind::Satiety), chain_of(&app, c).last, pos_of(&app, c));
    assert_eq!(chain_of(&app, c).last, Some((EAT, Outcome::Success)));
    let left = app.world().get::<Edible>(f).map(|e| e.nutrition).unwrap_or(0.0);
    assert!(left < 100.0 && left > 0.0, "food left {left}");
}

#[test]
fn a3_attack_kill_then_eat_the_corpse() {
    let mut app = app();
    let minnow = creature(&mut app, (10.0, 4.0), 1.0, G, [50.0, 50.0, 50.0, 30.0, 50.0, 50.0, 0.0], 0.5, false);
    // Max speed 2.0: a 6 m chase at a run fits the 5 s MoveTo limit.
    let pike = creature(&mut app, (4.0, 4.0), 3.0, G, [20.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 2.0, true);
    app.world_mut().entity_mut(pike).insert(ActionRates { bite_power: 20.0, bite_size: 3, ..quiet_actions() });
    let at = Vec2::new(10.0, 4.0);
    assert!(push(&mut app, pike, order(ATTACK, Some(at))));
    let sat0 = stat(&app, pike, StatKind::Satiety);

    // Bites until the minnow dies: one Died.
    assert!(run_until(&mut app, 3000, |a| !a.world().resource::<Rec>().died.is_empty()));
    let died = app.world().resource::<Rec>().died.clone();
    assert_eq!(died.len(), 1, "one Died");
    assert_eq!(died[0].entity, minnow);

    // The test plays sim: the minnow goes, and a corpse with Edible stays where it died.
    let mp = pos_of(&app, minnow);
    app.world_mut().despawn(minnow);
    app.world_mut().spawn((Transform2 { pos: mp, size: 1.0, layer: G }, Edible { nutrition: 50.0 }));

    // The tick after: Attack ends Success and Eat on that cell is current, with no new order.
    let mut seen = false;
    for _ in 0..20 {
        app.update();
        let ch = chain_of(&app, pike);
        if ch.last == Some((ATTACK, Outcome::Success)) {
            assert_eq!(ch.current_action(), Some(EAT), "Eat runs next");
            let tgt = ch.current.as_ref().and_then(|r| r.order.target).map(|t| t.pos);
            assert_eq!(tgt, Some(mp));
            seen = true;
            break;
        }
    }
    assert!(seen, "Attack never ended in Success");
    assert!(run_until(&mut app, 3000, |a| stat(a, pike, StatKind::Satiety) > sat0 + 1.0), "the pike did not eat");
}

#[test]
fn a4_cancel_mid_move() {
    let mut app = app();
    let c = creature(&mut app, (5.0, 5.0), 1.0, G, [50.0; 7], 1.0, true);
    push(&mut app, c, order(WANDER, None));
    push(&mut app, c, order(SLEEP, None));
    push(&mut app, c, order(WANDER, None));
    run_ticks(&mut app, 3);
    assert!(intent(&app, c).speed > 0.0, "walking before the cancel");
    app.world_mut().get_mut::<ActionChain>(c).unwrap().cancel();
    app.update();
    assert_eq!(intent(&app, c).speed, 0.0, "disable stopped the move");
    let ch = chain_of(&app, c);
    assert!(ch.queue.is_empty());
    assert!(ch.current.is_none());
    assert_eq!(ch.last, Some((WANDER, Outcome::Canceled)));
}

#[test]
fn a4_cancel_lets_a_drop_finish() {
    let mut app = app();
    let c = creature(&mut app, (8.0, 8.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 100.0], 1.0, true);
    push(&mut app, c, order(TOILET, None));
    push(&mut app, c, order(WANDER, None));
    run_ticks(&mut app, 6); // 0.2 s into the 1 s drop
    assert_eq!(chain_of(&app, c).current_action(), Some(TOILET));
    app.world_mut().get_mut::<ActionChain>(c).unwrap().cancel();
    let start = now(&app);
    let done = run_until(&mut app, 100, |a| chain_of(a, c).is_idle());
    assert!(done, "the drop never ended");
    let took = now(&app) - start;
    assert!((20..=26).contains(&took), "the drop ends at 1 s, took {took} ticks");
    let ch = chain_of(&app, c);
    assert_eq!(ch.last, Some((TOILET, Outcome::Success)), "a drop that finished is a success, not Canceled");
    assert!(ch.queue.is_empty());
    assert_eq!(app.world().resource::<Rec>().spawns.len(), 1, "the poop was sent");
}

#[test]
fn a5_empty_bites_fail_gone_with_no_signal() {
    let mut app = app();
    // Eat towards an empty cell 3 m away.
    let c = creature(&mut app, (2.0, 2.0), 1.0, G, [50.0; 7], 1.0, true);
    push(&mut app, c, order(EAT, Some(Vec2::new(5.0, 2.0))));
    let mut bites = 0;
    let done = run_until(&mut app, 2000, |a| {
        bites += metrics(a).bites;
        chain_of(a, c).last.is_some()
    });
    assert!(done);
    assert_eq!(chain_of(&app, c).last, Some((EAT, Outcome::Fail(FailCode::Gone))));
    assert_eq!(bites, 0, "no Bite signal");

    // Attack on a cell with nothing on the layer.
    let a = creature(&mut app, (12.0, 8.0), 1.0, G, [50.0; 7], 1.0, true);
    push(&mut app, a, order(ATTACK, Some(Vec2::new(15.0, 8.0))));
    let mut bites2 = 0;
    let done = run_until(&mut app, 2000, |w| {
        bites2 += metrics(w).bites;
        chain_of(w, a).last.is_some()
    });
    assert!(done);
    assert_eq!(chain_of(&app, a).last, Some((ATTACK, Outcome::Fail(FailCode::Gone))));
    assert_eq!(bites2, 0);
}

/// A scene around one 3-texel bite square on Ground, x 9..11 and y 9..11 (centre texel (10, 10)).
/// Returns (actor pike, minnow on (10,10), 3x3 body with 3 texels inside, outside body, crowd body, food).
fn bite_scene(app: &mut App) -> (Entity, Entity, Entity, Entity, Entity, Entity) {
    // Actor: footprint x 11..13, y 9..11. Its own square covers 3 of its texels.
    let pike = creature(app, (1.25, 1.05), 3.0, G, [0.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    // A 1-texel minnow on (10, 10), inside the square.
    let minnow = creature(app, (1.05, 1.05), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    // A 3x3 body, footprint x 7..9, y 9..11: 3 texels in the square.
    let body3 = creature(app, (0.85, 1.05), 3.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    // Outside the square: texel (13, 13).
    let outside = creature(app, (1.35, 1.35), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    // The other layer: a Crowd body on (10, 10).
    let crowd = creature(app, (1.05, 1.05), 1.0, Layer::Crowd, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    // Food: one texel with 10 nutrition at (9, 9).
    let f = food(app, (0.95, 0.95), 10.0);
    (pike, minnow, body3, outside, crowd, f)
}

#[test]
fn a6_bite_hits_the_cell_and_food_pays_the_actor() {
    let mut app = app();
    let (pike, minnow, body3, outside, crowd, f) = bite_scene(&mut app);
    let bite = Bite { cell: IVec2::new(10, 10), layer: CollisionLayer::Ground, power: 6.0, size: 3 };
    app.world_mut().resource_mut::<Inject>().0.push((Some(pike), bite));
    app.update();

    let hp = |a: &App, e: Entity| a.world().get::<Stats>(e).unwrap().get(StatKind::Health);
    assert!((hp(&app, minnow) - 94.0).abs() < 1e-3, "minnow loses the full power: {}", hp(&app, minnow));
    assert!((hp(&app, body3) - 98.0).abs() < 1e-3, "3 of 9 texels: power x 3/9: {}", hp(&app, body3));
    assert!((hp(&app, pike) - 100.0).abs() < 1e-3, "the actor loses nothing: {}", hp(&app, pike));
    assert!((hp(&app, outside) - 100.0).abs() < 1e-3, "outside untouched");
    assert!((hp(&app, crowd) - 100.0).abs() < 1e-3, "other layer untouched");

    // Food: the actor gains what the food loses, and at most the power.
    let left = app.world().get::<Edible>(f).unwrap().nutrition;
    let gained = stat(&app, pike, StatKind::Satiety);
    let lost = 10.0 - left;
    assert!((lost - gained).abs() < 1e-4, "food lost {lost}, actor gained {gained}");
    assert!(gained > 0.0 && gained <= 6.0 + 1e-4);
}

#[test]
fn a6_two_snails_share_one_dot() {
    let mut app = app();
    let snail = [0.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0];
    let s1 = creature(&mut app, (0.45, 0.45), 1.0, G, snail, 1.0, false);
    let s2 = creature(&mut app, (0.45, 0.45), 1.0, G, snail, 1.0, false);
    let f = food(&mut app, (0.45, 0.45), 10.0);
    let b = Bite { cell: IVec2::new(4, 4), layer: CollisionLayer::Ground, power: 20.0, size: 1 };
    {
        let mut inj = app.world_mut().resource_mut::<Inject>();
        inj.0.push((Some(s1), b));
        inj.0.push((Some(s2), b));
    }
    app.update();
    let gained = stat(&app, s1, StatKind::Satiety) + stat(&app, s2, StatKind::Satiety);
    let left = app.world().get::<Edible>(f).map(|e| e.nutrition).unwrap_or(0.0);
    assert!(gained <= 10.0 + 1e-4, "two snails got {gained} from a dot of 10");
    assert!((gained - (10.0 - left)).abs() < 1e-4, "food lost what they got: {gained} vs {}", 10.0 - left);
}

#[test]
fn a7_two_biters_both_apply() {
    let mut app = app();
    let minnow = creature(&mut app, (1.05, 1.05), 1.0, G, [50.0, 50.0, 50.0, 40.0, 50.0, 50.0, 0.0], 1.0, false);
    let p1 = creature(&mut app, (0.25, 1.05), 3.0, G, [50.0; 7], 1.0, false);
    let p2 = creature(&mut app, (1.65, 1.05), 3.0, G, [50.0; 7], 1.0, false);
    let b = Bite { cell: IVec2::new(10, 10), layer: CollisionLayer::Ground, power: 30.0, size: 3 };
    {
        let mut inj = app.world_mut().resource_mut::<Inject>();
        inj.0.push((Some(p1), b));
        inj.0.push((Some(p2), b));
    }
    app.update();
    // Health 40: one bite of 30 would leave 10, so reaching 0 (clamped) needs both.
    let hp = stat(&app, minnow, StatKind::Health);
    assert_eq!(hp, 0.0, "both bites apply (Health clamps at 0): {hp}");
    run_ticks(&mut app, 20);
    let died = app.world().resource::<Rec>().died.clone();
    assert_eq!(died.len(), 1, "exactly one Died");
    assert_eq!(died[0].entity, minnow);
}

#[test]
fn a8_flee_points_away_and_prefers_weed() {
    // Arrival is farther from the fixed point than the start (app level).
    let mut app = app();
    let start = Vec2::new(12.8, 8.0);
    let fixed = Vec2::new(10.8, 8.0);
    let c = creature(&mut app, (start.x, start.y), 1.0, G, [50.0; 7], 1.0, true);
    push(&mut app, c, Order { action: FLEE, target: Some(Target { pos: fixed, layer: G, mask: ColorMask::EMPTY }) });
    assert!(run_until(&mut app, 3000, |a| chain_of(a, c).is_idle()));
    assert_eq!(chain_of(&app, c).last, Some((FLEE, Outcome::Success)));
    assert!(pos_of(&app, c).distance(fixed) > start.distance(fixed) + 3.0);

    // Weed on one side of the cone: the chosen point is under weed in at least 80 of 100 seeds.
    let mut hits = 0;
    for seed in 0..100u64 {
        let mut rng = SimRng::from_seed(seed);
        let mut fx = Fx::new([50.0; 7]);
        let p = Vec2::new(rng.range_f32(8.0, 17.0), rng.range_f32(6.0, 10.0));
        let ang = rng.range_f32(0.0, std::f32::consts::TAU);
        let d0 = rng.range_f32(2.0, 5.0);
        let tgt = p - Vec2::from_angle(ang) * d0;
        let dir = (p - tgt).normalize();
        let perp = Vec2::new(-dir.y, dir.x);
        for y in 0..fx.ws.h {
            for x in 0..fx.ws.w {
                let rel = ln_core::texel_centre(IVec2::new(x as i32, y as i32)) - p;
                let (fwd, side) = (rel.dot(dir), rel.dot(perp));
                if (2.0..=10.0).contains(&fwd) && (1.5..=8.0).contains(&side) {
                    fx.color.layers[Layer::LowerGrass.index()].mask.set(x, y, ColorMask::from_bucket(0));
                }
            }
        }
        let path = empty_path();
        let mut s = Sub::MoveTo { goal: Goal::Away { dist: 6.0 }, gait: Gait::Run, point: Vec2::ZERO };
        s.enable(&fx.input(&path, p, Some(tgt), 0.0), &mut rng);
        let Sub::MoveTo { point, .. } = s else { unreachable!() };
        let t = ln_core::to_texel(point);
        if !fx.color.layers[Layer::LowerGrass.index()].mask.get(t.x as u32, t.y as u32).is_empty() {
            hits += 1;
        }
    }
    assert!(hits >= 80, "under weed in {hits} of 100 seeds");
}

#[test]
fn a9_forced_toilet_drops_one_poop() {
    let mut app = app();
    let c = creature(&mut app, (3.0, 3.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 100.0], 1.0, true);
    food(&mut app, (9.0, 3.0), 100.0);
    push(&mut app, c, order(EAT, Some(Vec2::new(9.0, 3.0))));
    push(&mut app, c, order(WANDER, None));
    push(&mut app, c, order(SLEEP, None));
    run_ticks(&mut app, 5);
    assert_eq!(chain_of(&app, c).current_action(), Some(EAT));

    force(&mut app, c, order(TOILET, None));
    let at = pos_of(&app, c);
    app.update();
    let ch = chain_of(&app, c);
    assert_eq!(ch.current_action(), Some(TOILET));
    assert!(ch.queue.is_empty(), "queue cleared");
    assert_eq!(ch.last, Some((EAT, Outcome::Canceled)));
    run_ticks(&mut app, 40);
    let spawns = app.world().resource::<Rec>().spawns.clone();
    assert_eq!(spawns.len(), 1, "one poop");
    assert_eq!(spawns[0].kind, SpawnKind::Poop);
    assert_eq!(spawns[0].layer, G);
    assert!(spawns[0].pos.distance(at) < 0.3);
    assert_eq!(stat(&app, c, StatKind::Toilet), 0.0);
}

#[test]
fn a10_step_order_and_one_tick_trace() {
    // Schedule: the stamp runs after the run loop and before the apply systems, in the same tick.
    #[derive(Resource, Default)]
    struct Probe {
        seen_in_apply: Option<f32>,
    }
    fn probe(map: Res<BiteMap>, mut p: ResMut<Probe>) {
        p.seen_in_apply = Some(map.hurt[0].get(10, 10));
    }
    let mut app = app();
    app.init_resource::<Probe>();
    app.add_systems(FixedUpdate, probe.after(ActionSet::Stamp).before(ActionSet::Apply));

    // Eat with food on the creature's own texel: PathTo and MoveTo succeed at once, then Bite.
    let c = creature(&mut app, (1.05, 1.05), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, false);
    let f = food(&mut app, (1.05, 1.05), 100.0);
    push(&mut app, c, order(EAT, Some(Vec2::new(1.05, 1.05))));
    let cursor = |a: &App| chain_of(a, c).current.as_ref().map(|r| r.cursor);
    app.update();
    assert_eq!(cursor(&app), Some(1), "PathTo succeeded and MoveTo is enabled in one tick");
    app.update();
    assert_eq!(cursor(&app), Some(2), "MoveTo succeeded and Bite is enabled in the same tick");

    let sat_before = stat(&app, c, StatKind::Satiety);
    let nut_before = app.world().get::<Edible>(f).unwrap().nutrition;
    app.update();
    // The bite of this tick: the stat and food changes happen now, and the stamp came before the apply.
    assert!(app.world().resource::<Probe>().seen_in_apply.unwrap() > 0.0, "stamp ran before apply");
    assert!(stat(&app, c, StatKind::Satiety) > sat_before, "stat change at the bite tick");
    assert!(app.world().get::<Edible>(f).unwrap().nutrition < nut_before, "food change at the bite tick");
    // Next tick: no new bite yet, so the bite map is clear.
    app.update();
    let map = app.world().resource::<BiteMap>();
    assert_eq!(map.hurt[0].get(10, 10), 0.0, "bite map clear at t+1");
    assert!(map.dirty.is_empty());
}

#[test]
fn a11_queue_order_force_and_full_queue() {
    let mut app = app();
    // Wander, Sleep (already rested, so it ends at once), Wander: in that order.
    let c = creature(&mut app, (8.0, 8.0), 1.0, G, [50.0, 95.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    push(&mut app, c, order(WANDER, None));
    push(&mut app, c, order(SLEEP, None));
    push(&mut app, c, order(WANDER, None));
    let mut seq: Vec<ActionId> = Vec::new();
    let done = run_until(&mut app, 4000, |a| {
        let ch = chain_of(a, c);
        if let Some((act, Outcome::Success)) = ch.last {
            if seq.last() != Some(&act) {
                seq.push(act);
            }
        }
        ch.is_idle()
    });
    assert!(done, "queue never drained");
    assert_eq!(seq, vec![WANDER, SLEEP, WANDER]);

    // force(Idle) during a Sleep: Sleep stops, the queue is cleared, Idle runs.
    let s = creature(&mut app, (4.0, 4.0), 1.0, G, [50.0, 10.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    push(&mut app, s, order(SLEEP, None));
    push(&mut app, s, order(WANDER, None));
    run_ticks(&mut app, 3);
    assert_eq!(chain_of(&app, s).current_action(), Some(SLEEP));
    force(&mut app, s, order(IDLE, None));
    app.update();
    let ch = chain_of(&app, s);
    assert_eq!(ch.current_action(), Some(IDLE));
    assert!(ch.queue.is_empty());
    assert_eq!(ch.last, Some((SLEEP, Outcome::Canceled)));

    // A fifth push to a full queue returns false.
    let q = creature(&mut app, (6.0, 6.0), 1.0, G, [50.0; 7], 1.0, true);
    for _ in 0..4 {
        assert!(push(&mut app, q, order(IDLE, None)));
    }
    assert!(!push(&mut app, q, order(IDLE, None)), "fifth push refused");
}


/// A1, stat costs: each sub-action pays its own (move, path, bite, sleep, poop, idle); Intercourse pays nothing.
#[test]
fn a1_stat_costs() {
    let mut fx = Fx::new([50.0, 50.0, 50.0, 50.0, 50.0, 50.0, 0.0]);
    let r = fx.rates.clone();
    let path = empty_path();
    let mut rng = SimRng::from_seed(2);
    let (sat, en, toi) = (StatKind::Satiety.index(), StatKind::Energy.index(), StatKind::Toilet.index());
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let p = Vec2::new(3.0, 3.0);
    let far = Vec2::new(9.0, 3.0);

    // MoveTo: Walk at 0.4 of max speed pays move × 0.16; Run pays the full move cost.
    let mut w = Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO };
    w.enable(&fx.input(&path, p, Some(far), 0.0), &mut rng);
    let o = w.update(&fx.input(&path, p, Some(far), DT));
    assert!(close(o.stat_rate[sat], -r.satiety_move * 0.16) && close(o.stat_rate[en], -r.energy_move * 0.16));
    let mut run = Sub::MoveTo { goal: Goal::Target, gait: Gait::Run, point: Vec2::ZERO };
    run.enable(&fx.input(&path, p, Some(far), 0.0), &mut rng);
    let o = run.update(&fx.input(&path, p, Some(far), DT));
    assert!(close(o.stat_rate[sat], -r.satiety_move) && close(o.stat_rate[en], -r.energy_move));

    // PathTo: walking a route pays the walk cost; waiting for the route pays nothing.
    let goal = Vec2::new(6.0, 2.0);
    let mut pt = Sub::PathTo { point: Vec2::ZERO };
    pt.enable(&fx.input(&path, Vec2::new(2.0, 2.0), Some(goal), 0.0), &mut rng);
    let ready = path_with(PathStatus::Ready, &[Vec2::new(3.0, 2.0), goal]);
    let o = pt.update(&fx.input(&ready, Vec2::new(2.0, 2.0), Some(goal), DT));
    assert!(close(o.stat_rate[sat], -r.satiety_move * 0.16) && close(o.stat_rate[en], -r.energy_move * 0.16));
    let o = pt.update(&fx.input(&path, Vec2::new(2.0, 2.0), Some(goal), DT));
    assert_eq!((o.stat_rate[sat], o.stat_rate[en]), (0.0, 0.0));

    // Bite: each bite costs Energy and adds Toilet, once.
    fx.food.layers[0].set(5, 5, 100.0);
    let cell = Vec2::new(0.55, 0.55);
    let mut b = Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: false };
    let o = b.update(&fx.input(&path, Vec2::new(0.6, 0.6), Some(cell), DT));
    assert!(o.bite.is_some());
    assert!(close(o.stat_once[en], -r.bite_energy) && close(o.stat_once[toi], r.bite_toilet));
    let o = b.update(&fx.input(&path, Vec2::new(0.6, 0.6), Some(cell), DT));
    assert!(o.bite.is_none() && o.stat_once[en] == 0.0 && o.stat_once[toi] == 0.0, "no bite, no cost");

    // Sleep: costs Satiety per s.
    let mut s = Sub::Sleep { until_energy: 90.0 };
    assert!(close(s.update(&fx.input(&path, p, None, DT)).stat_rate[sat], -r.sleep_satiety));

    // DropPoop: Energy once, at the drop.
    let mut d = Sub::DropPoop { left: DT };
    let o = d.update(&fx.input(&path, p, None, 0.0));
    assert_eq!(o.state, StepState::Success);
    assert!(close(o.stat_once[en], -r.poop_energy));

    // Idle: a little Satiety and Energy per s.
    let mut i = Sub::Idle { left: None };
    let o = i.update(&fx.input(&path, p, None, 0.0));
    assert!(close(o.stat_rate[sat], -r.idle_satiety) && close(o.stat_rate[en], -r.idle_energy));

    // Intercourse: no cost.
    let mut h = Sub::Intercourse { until_social: 90.0, next_spray: 0.0 };
    let o = h.update(&fx.input(&path, p, None, DT));
    assert_eq!((o.stat_rate[sat], o.stat_rate[en]), (0.0, 0.0));
}

/// D6, actions half: Intercourse sends one Dna request every spray_every s while Social >= spray_social.
/// Below the threshold, or with spray_social 0 (females), it sends none. The sub-action never checks sex.
#[test]
fn d6_actions_spray_requests_follow_social_and_rates() {
    fn dna_requests(app: &App) -> usize {
        app.world().resource::<Rec>().spawns.iter().filter(|s| s.kind == SpawnKind::Dna).count()
    }
    let here = Vec2::new(3.0, 3.0);

    // Male, Social 60, spray from 50 every 1 s, already on the target: about one spray per s.
    let mut app = crate::app();
    let male = creature(&mut app, (3.0, 3.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 60.0, 0.0], 1.0, true);
    app.world_mut().entity_mut(male).insert(ActionRates { spray_social: 50.0, spray_every: 1.0, ..quiet_actions() });
    push(&mut app, male, order(actions::ids::SOCIALIZE, Some(here)));
    run_ticks(&mut app, 90);
    let n = dna_requests(&app);
    assert!((2..=4).contains(&n), "male sprays about 3 times in 3 s, got {n}");
    let sprays: Vec<SpawnRequest> = app.world().resource::<Rec>().spawns.iter().filter(|s| s.kind == SpawnKind::Dna).copied().collect();
    assert!(sprays.iter().all(|s| s.parent == male && s.layer == G));

    // Same male, Social 40 (below 50): one second of Socialize, no spray yet.
    let mut app = crate::app();
    let low = creature(&mut app, (3.0, 3.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 40.0, 0.0], 1.0, true);
    app.world_mut().entity_mut(low).insert(ActionRates { spray_social: 50.0, spray_every: 1.0, ..quiet_actions() });
    push(&mut app, low, order(actions::ids::SOCIALIZE, Some(here)));
    run_ticks(&mut app, 30);
    assert_eq!(dna_requests(&app), 0, "below spray_social: no spray");

    // Female (spray_social 0) at Social 60: Intercourse runs, no spray.
    let mut app = crate::app();
    let female = creature(&mut app, (3.0, 3.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 60.0, 0.0], 1.0, true);
    app.world_mut().entity_mut(female).insert(ActionRates { spray_social: 0.0, spray_every: 1.0, ..quiet_actions() });
    push(&mut app, female, order(actions::ids::SOCIALIZE, Some(here)));
    run_ticks(&mut app, 90);
    assert_eq!(dna_requests(&app), 0, "female never sprays");
    assert!(stat(&app, female, StatKind::Social) > 60.0, "she still socialises");
}

// ---- A12 - A15: the cancel timeout, tracking, step timers and finished ----------------------------

/// A sub-action list for a hand-built running action.
fn steps_of(subs: &[Sub]) -> ArrayVec<Sub, MAX_STEPS> {
    let mut v = ArrayVec::new();
    for s in subs {
        v.push(*s);
    }
    v
}

#[test]
fn a12_cancel_timeout_stops_a_sub_action_that_ignores_the_token() {
    let mut app = app();
    // A drop that takes 100 s: it ignores the token, so only the cancel timeout can stop it.
    app.world_mut().resource_mut::<ActionsConfig>().step_time.drop_poop = 1000.0;
    let c = creature(&mut app, (8.0, 8.0), 1.0, G, [50.0; 7], 1.0, true);
    app.world_mut().get_mut::<ActionChain>(c).unwrap().current = Some(Running {
        order: order(TOILET, None),
        steps: steps_of(&[Sub::DropPoop { left: 100.0 }]),
        cursor: 0,
        in_step: 0.0,
        ticks: 0,
    });
    run_ticks(&mut app, 10);
    app.world_mut().get_mut::<ActionChain>(c).unwrap().cancel();
    let start = now(&app);
    let mut counted = 0;
    let done = run_until(&mut app, 300, |a| {
        counted += metrics(a).cancel_timeouts;
        chain_of(a, c).is_idle()
    });
    assert!(done, "the cancel timeout never stopped the action");
    assert_eq!(counted, 1, "counted once");
    let took = now(&app) - start;
    assert!((85..=95).contains(&took), "3 s after the cancel, took {took} ticks");
    assert_eq!(chain_of(&app, c).last, Some((TOILET, Outcome::Canceled)));
}

#[test]
fn a13_attack_follows_a_moving_target_and_a_gone_target_fails() {
    let mut app = app();
    let prey_colour = Rgba8::rgb(40, 200, 240);
    // A slow minnow with its own colour, swimming east at 0.3 m/s; the pike chases it by tracking the colour.
    let minnow = creature(&mut app, (10.0, 4.0), 1.0, G, [50.0, 50.0, 50.0, 1000.0, 50.0, 50.0, 0.0], 0.5, true);
    app.world_mut().entity_mut(minnow).insert(Render::new(prey_colour));
    app.world_mut().get_mut::<MoveIntent>(minnow).unwrap().target = Vec2::new(20.0, 4.0);
    app.world_mut().get_mut::<MoveIntent>(minnow).unwrap().speed = 0.3;
    // Max speed 2.0: a 6 m chase at a run fits the 5 s MoveTo limit.
    let pike = creature(&mut app, (4.0, 4.0), 3.0, G, [20.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 2.0, true);
    app.world_mut().entity_mut(pike).insert(ActionRates { bite_power: 20.0, bite_size: 3, ..quiet_actions() });
    let mask = ColorMask::of(prey_colour);
    let aim = Order { action: ATTACK, target: Some(Target { pos: Vec2::new(10.0, 4.0), layer: G, mask }) };
    assert!(push(&mut app, pike, aim));

    let hurt = run_until(&mut app, 3000, |a| stat(a, minnow, StatKind::Health) < 1000.0);
    assert!(hurt, "the bite never landed on the moving minnow");
    let moved = pos_of(&app, minnow);
    assert!(moved.x > 10.5, "the minnow swam on: {moved:?}");
    let tgt = chain_of(&app, pike).current.as_ref().and_then(|r| r.order.target).map(|t| t.pos);
    let tgt = tgt.expect("the pike still has its target");
    assert!(tgt.distance(moved) < 1.0, "the pike's target followed the minnow: {tgt:?} vs {moved:?}");

    // A target that vanishes before any bite: it stays where it was last seen, and the bite fails Gone.
    let m2 = creature(&mut app, (10.0, 12.0), 1.0, G, [50.0, 50.0, 50.0, 1000.0, 50.0, 50.0, 0.0], 0.5, false);
    app.world_mut().entity_mut(m2).insert(Render::new(prey_colour));
    let p2 = creature(&mut app, (8.0, 12.0), 3.0, G, [20.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 2.0, true);
    app.world_mut().entity_mut(p2).insert(ActionRates { bite_power: 20.0, bite_size: 3, ..quiet_actions() });
    let seen_at = Vec2::new(10.0, 12.0);
    assert!(push(&mut app, p2, Order { action: ATTACK, target: Some(Target { pos: seen_at, layer: G, mask }) }));
    app.world_mut().despawn(m2);
    let done = run_until(&mut app, 2000, |a| chain_of(a, p2).last.is_some());
    assert!(done);
    assert_eq!(chain_of(&app, p2).last, Some((ATTACK, Outcome::Fail(FailCode::Gone))));
}

#[test]
fn a14_finished_is_set_when_the_chain_runs_dry() {
    let mut app = app();
    let c = creature(&mut app, (8.0, 8.0), 1.0, G, [50.0; 7], 1.0, true);
    push(&mut app, c, order(WANDER, None));
    app.world_mut().entity_mut(c).insert(Decision::default());
    let mut finished_while_running = false;
    let mut finished_when_idle = false;
    let done = run_until(&mut app, 2000, |a| {
        let idle = chain_of(a, c).is_idle();
        let f = a.world().get::<Decision>(c).unwrap().finished;
        if idle {
            finished_when_idle = f;
        } else if f {
            finished_while_running = true;
        }
        idle
    });
    assert!(done, "the wander never ended");
    assert!(!finished_while_running, "finished is false while the chain runs");
    assert!(finished_when_idle, "finished is set on the tick the chain runs dry");
}

#[test]
fn a15_step_timers_skip_a_stuck_step() {
    let mut app = app();
    // A rock at (4.5, 2.0): a MoveTo to a point inside it never arrives.
    spawn_rock(app.world_mut(), Vec2::new(4.5, 2.0), 20.0, CollisionMask::GROUND);
    let inside = Vec2::new(4.5, 2.0);

    // Socialize: MoveTo (stuck) then Intercourse. The MoveTo is skipped at 5 s and Intercourse starts.
    let s = creature(&mut app, (2.0, 2.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    push(&mut app, s, order(SOCIALIZE, Some(inside)));
    let mut skips = 0;
    let reached = run_until(&mut app, 400, |a| {
        skips += metrics(a).skipped[0];
        chain_of(a, s).current.as_ref().is_some_and(|r| r.cursor == 1)
    });
    assert!(reached, "the stuck MoveTo was never skipped");
    assert_eq!(skips, 1, "one MoveTo skip counted");
    assert_eq!(chain_of(&app, s).current_action(), Some(SOCIALIZE), "the next step of the same action runs");

    // A lone MoveTo that is skipped ends the action with Success.
    let w = creature(&mut app, (2.0, 8.0), 1.0, G, [50.0; 7], 1.0, true);
    app.world_mut().get_mut::<ActionChain>(w).unwrap().current = Some(Running {
        order: order(WANDER, Some(inside)),
        steps: steps_of(&[Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: Vec2::ZERO }]),
        cursor: 0,
        in_step: 0.0,
        ticks: 0,
    });
    let done = run_until(&mut app, 400, |a| chain_of(a, w).is_idle());
    assert!(done, "the lone MoveTo never ended");
    assert_eq!(chain_of(&app, w).last, Some((WANDER, Outcome::Success)), "skipped last step ends with Success");

    // Each sub-action's limit comes from step_time: MoveTo 2 s here, so the skip comes after about 60 ticks.
    app.world_mut().resource_mut::<ActionsConfig>().step_time.move_to = 2.0;
    let q = creature(&mut app, (2.0, 2.0), 1.0, G, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0], 1.0, true);
    let t0 = now(&app);
    push(&mut app, q, order(SOCIALIZE, Some(inside)));
    let reached = run_until(&mut app, 400, |a| chain_of(a, q).current.as_ref().is_some_and(|r| r.cursor == 1));
    assert!(reached);
    let took = now(&app) - t0;
    assert!((58..=70).contains(&took), "MoveTo 2 s: skipped after {took} ticks");
}
