//! Actions tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, PathfindingPlugin,
//! StatsPlugin, ActionsPlugin). Creatures receive random orders as the actions example does; the page can
//! order the selected one by hand. Stand-ins play the sim's part (host-only): a grey corpse where a creature
//! died, a brown poop where a SpawnRequest says. The actions crate sees only chains, stats and the maps.

use std::collections::{HashMap, VecDeque};

use actions::bite::SpawnRequest;
use actions::chain::{ActionChain, Order, Target};
use actions::ids::{ATTACK, EAT, FLEE, REST, SLEEP, SOCIALIZE, TOILET};
use actions::{ActionRates, ActionSet, ActionsMetrics, ActionsPlugin, BiteMap};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::TimePlugin;
use ln_core::{ActionId, ColorMask, Curve, CorePlugin, Layer, Render, Rgba8, SimRng, SimTick, TickSet, Transform2, Vec2, DT, TICK_HZ};
use maps::{footprint, CollisionLayer, CollisionMask, Edible, MapStatic, MapsPlugin, NutritionMap, WorldSize};
use pathfinding::{Path, PathRequest, PathStatus};
use physics::scenario::{spawn_body, spawn_rock};
use physics::PhysicsPlugin;
use serde_json::{json, Value};
use stats::{Bio, Dead, DeathCause, Died, StatRates, Stats, StatsPlugin, StatsSet};

use crate::{despawn_all, hex_of, log};

const DARK: [u8; 4] = [16, 24, 24, 255];
const CORPSE: Rgba8 = Rgba8::rgb(150, 150, 150);
const POOP: Rgba8 = Rgba8::rgb(120, 70, 30);
const LOG_BROWN: Rgba8 = Rgba8::rgb(140, 90, 40);
const WEED: Rgba8 = Rgba8::rgb(40, 200, 40);
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const MIN_CREATURES: u32 = 20;
const MAX_CREATURES: u32 = 2000;
/// Corpse and poop decay: 30 s and 20 s.
const CORPSE_TICKS: u64 = 900;
const POOP_TICKS: u64 = 600;
const CORPSE_NUTRITION: f32 = 40.0;
const POOP_NUTRITION: f32 = 5.0;
/// Random targets: creatures within this many metres.
const NEAR_M: f32 = 10.0;
/// The Actions tab's action names, by id (0 to 8).
const NAMES: [&str; 9] = ["wander", "idle", "eat", "attack", "flee", "rest", "socialize", "toilet", "sleep"];
/// Legend colours by action id (wander grey, idle white, eat orange, attack pink, flee red, rest brown,
/// socialize violet, toilet yellow, sleep blue).
const ACTION_PX: [[u8; 4]; 9] = [
    [120, 120, 120, 255],
    [240, 240, 240, 255],
    [255, 138, 61, 255],
    [255, 96, 180, 255],
    [255, 64, 64, 255],
    [140, 90, 40, 255],
    [199, 125, 255, 255],
    [220, 200, 60, 255],
    [61, 140, 255, 255],
];
/// The strip keeps 30 sim s; metrics are averaged over the same window.
const WINDOW_TICKS: usize = 900;

/// Marks a log: REST orders go to the nearest one.
#[derive(Component)]
struct Log;

/// Corpse or poop: removed at `until`.
#[derive(Component)]
struct Decay {
    until: u64,
}

/// A creature's rates before the page's scaling (bite power and interval are set from the page).
#[derive(Component)]
struct Base(ActionRates);

/// Page settings, read by the systems.
#[derive(Resource, Clone, Copy)]
struct Cfg {
    /// Orders are pushed while the queue holds fewer than this.
    queue_below: usize,
    /// Chance per sim s that a creature is forced into a new action or cancelled.
    interrupt: f32,
    /// Bite power scale and bite interval (s), applied to every creature.
    power: f32,
    bite_interval: f32,
    /// Food dots per sim s and their nutrition.
    food_rate: f32,
    food_nutrition: f32,
}

impl Default for Cfg {
    fn default() -> Self {
        Self { queue_below: 2, interrupt: 0.05, power: 1.0, bite_interval: 0.5, food_rate: 2.0, food_nutrition: 30.0 }
    }
}

/// Written by the page's selection and by manual orders. Creatures listed here get no random orders.
#[derive(Resource, Default)]
struct Selected(Option<Entity>);

#[derive(Resource, Default)]
struct Held(Option<Entity>);

#[derive(Resource)]
struct OrderRng(SimRng);

#[derive(Resource, Default)]
struct FoodClock(f32);

/// Positions for the random orders, rebuilt each tick.
#[derive(Resource, Default)]
struct Snap {
    creatures: Vec<(Entity, Vec2, Layer)>,
    food: Vec<Vec2>,
    logs: Vec<Vec2>,
}

/// The per-tick metrics of the last 30 sim s.
#[derive(Resource, Default)]
struct Window(VecDeque<ActionsMetrics>);

/// The selected creature's current action per tick (newest last), and its last log state.
#[derive(Resource, Default)]
struct Strip {
    owner: Option<Entity>,
    ids: VecDeque<u8>,
    last_step: Option<(ActionId, u8)>,
}

/// Last seen `last` outcome per chain, for the fail log.
#[derive(Resource, Default)]
struct Seen(HashMap<Entity, Option<(ActionId, actions::Outcome)>>);

fn name_of(a: ActionId) -> &'static str {
    NAMES.get(a.0 as usize).copied().unwrap_or("?")
}

fn outcome_label(o: actions::Outcome) -> String {
    match o {
        actions::Outcome::Success => "success".into(),
        actions::Outcome::Canceled => "canceled".into(),
        actions::Outcome::Fail(c) => format!("fail:{}", fail_label(c)),
    }
}

fn fail_label(c: actions::FailCode) -> &'static str {
    match c {
        actions::FailCode::Gone => "gone",
        actions::FailCode::NoPath => "nopath",
        actions::FailCode::Timeout => "timeout",
        actions::FailCode::Unreachable => "unreachable",
    }
}

/// The name of a step: the variant's name from its Debug text.
fn sub_name(s: &actions::Sub) -> String {
    let d = format!("{s:?}");
    d.split(|c: char| c == ' ' || c == '{' || c == '(').next().unwrap_or("?").to_string()
}

fn stat_rates() -> StatRates {
    StatRates {
        safety_recover: 3.0,
        social_decay: 0.2,
        toilet_fill: 1.0,
        toilet_per_bite: 8.0,
        health_regen: 0.3,
        starve_below: 0.0,
        starve_curve: Curve::linear(),
        lonely_below: 0.0,
        lonely_health_loss: 0.0,
    }
}

/// Rates around the defaults, ±20%. Bites: 1 texel (minnow) or 3 (pike).
fn random_action_rates(rng: &mut SimRng, cfg: &Cfg) -> ActionRates {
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
        bite_power: spread(d.bite_power) * cfg.power,
        bite_size: if spread(1.0) < 1.0 { 1 } else { 3 },
        bite_interval: cfg.bite_interval,
        spray_social: d.spray_social,
        spray_every: d.spray_every,
    }
}

/// Random order for one creature: a target that fits the action (nearest food, nearest log, a creature
/// within 10 m, or none for self-actions).
fn random_order(rng: &mut SimRng, snap: &Snap, me: Entity, pos: Vec2, layer: Layer) -> Option<Order> {
    let nearest = |v: &[Vec2]| v.iter().copied().min_by(|a, b| a.distance(pos).total_cmp(&b.distance(pos)));
    let near_creature = |rng: &mut SimRng| -> Option<Vec2> {
        let n = snap.creatures.len();
        if n == 0 {
            return None;
        }
        for _ in 0..8 {
            let (e, p, _) = snap.creatures[rng.range_u32(0, n as u32) as usize];
            if e != me && p.distance(pos) <= NEAR_M {
                return Some(p);
            }
        }
        None
    };
    let at = |a: ActionId, p: Vec2, l: Layer| Some(Order { action: a, target: Some(Target { pos: p, layer: l, mask: ColorMask::EMPTY }) });
    let r = rng.next_f32();
    if r < 0.30 {
        nearest(&snap.food).and_then(|p| at(EAT, p, Layer::Ground))
    } else if r < 0.50 {
        Some(Order { action: ActionId::WANDER, target: None })
    } else if r < 0.56 {
        near_creature(rng).and_then(|p| at(ATTACK, p, layer))
    } else if r < 0.64 {
        near_creature(rng).and_then(|p| at(FLEE, p, layer))
    } else if r < 0.70 {
        nearest(&snap.logs).and_then(|p| at(REST, p, Layer::Ground))
    } else if r < 0.80 {
        near_creature(rng).and_then(|p| at(SOCIALIZE, p, layer))
    } else if r < 0.88 {
        Some(Order { action: TOILET, target: None })
    } else {
        Some(Order { action: SLEEP, target: None })
    }
}

fn snapshot_system(
    mut snap: ResMut<Snap>,
    creatures: Query<(Entity, &Transform2), With<ActionRates>>,
    food: Query<&Transform2, With<Edible>>,
    logs: Query<&Transform2, With<Log>>,
) {
    snap.creatures.clear();
    snap.creatures.extend(creatures.iter().map(|(e, t)| (e, t.pos, t.layer)));
    snap.food.clear();
    snap.food.extend(food.iter().map(|t| t.pos));
    snap.logs.clear();
    snap.logs.extend(logs.iter().map(|t| t.pos));
}

/// Keeps the page's queue short with random orders, and now and then interrupts (force or cancel).
fn orders_system(
    snap: Res<Snap>,
    cfg: Res<Cfg>,
    held: Res<Held>,
    mut rng: ResMut<OrderRng>,
    mut q: Query<(Entity, &Transform2, &mut ActionChain), Without<Dead>>,
) {
    let p_interrupt = cfg.interrupt * DT;
    for (e, t, mut chain) in &mut q {
        if Some(e) == held.0 || chain.pending.is_some() {
            continue;
        }
        if rng.0.next_f32() < p_interrupt {
            match rng.0.range_u32(0, 3) {
                0 => chain.cancel(),
                _ => {
                    if let Some(o) = random_order(&mut rng.0, &snap, e, t.pos, t.layer) {
                        chain.force(o);
                        log::push("info", format!("force: creature {} {}", e.index_u32(), name_of(o.action)));
                    }
                }
            }
            continue;
        }
        if chain.queue.len() < cfg.queue_below {
            if let Some(o) = random_order(&mut rng.0, &snap, e, t.pos, t.layer) {
                chain.push(o);
            }
        }
    }
}

/// Food dots at food_rate per sim s, on random ground.
fn food_system(mut commands: Commands, cfg: Res<Cfg>, mut clock: ResMut<FoodClock>, mut rng: Local<Option<SimRng>>) {
    let rng = rng.get_or_insert_with(|| SimRng::from_seed(0xF00D));
    clock.0 += cfg.food_rate * DT;
    while clock.0 >= 1.0 {
        clock.0 -= 1.0;
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        commands.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(WEED), Edible { nutrition: cfg.food_nutrition }));
    }
}

/// After the stats: a dead creature leaves a grey corpse (food) where it fell, and is removed.
fn death_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut died: MessageReader<Died>,
    mut sel: ResMut<Selected>,
) {
    for d in died.read() {
        let kind = match d.cause {
            DeathCause::Health => "health",
            DeathCause::Starved => "starved",
        };
        log::push(
            "warn",
            format!("tick {}: kill: creature {} by {kind} at ({:.1}, {:.1}) m", tick.0, d.entity.index_u32(), d.pos.x, d.pos.y),
        );
        commands.spawn((
            Transform2 { pos: d.pos, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(CORPSE),
            Edible { nutrition: CORPSE_NUTRITION },
            Decay { until: tick.0 + CORPSE_TICKS },
        ));
        commands.entity(d.entity).despawn();
        if sel.0 == Some(d.entity) {
            sel.0 = None;
        }
    }
}

/// After the actions: each SpawnRequest is a brown poop (food) that decays.
fn poop_system(mut commands: Commands, tick: Res<SimTick>, mut spawns: MessageReader<SpawnRequest>) {
    for s in spawns.read() {
        log::push("info", format!("tick {}: poop at ({:.1}, {:.1}) m", tick.0, s.pos.x, s.pos.y));
        commands.spawn((
            Transform2 { pos: s.pos, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(POOP),
            Edible { nutrition: POOP_NUTRITION },
            Decay { until: tick.0 + POOP_TICKS },
        ));
    }
}

fn decay_system(mut commands: Commands, tick: Res<SimTick>, q: Query<(Entity, &Decay)>) {
    for (e, d) in &q {
        if tick.0 >= d.until {
            commands.entity(e).despawn();
        }
    }
}

/// Logs each new outcome of a chain (fails, cancels) and each step the selected creature enables or disables.
/// Also keeps the selected creature's action strip (30 s, one id per tick).
fn history_system(
    tick: Res<SimTick>,
    sel: Res<Selected>,
    metrics: Res<ActionsMetrics>,
    mut window: ResMut<Window>,
    mut strip: ResMut<Strip>,
    mut seen: ResMut<Seen>,
    q: Query<(Entity, &ActionChain)>,
) {
    let now = tick.0;
    window.0.push_back(*metrics);
    while window.0.len() > WINDOW_TICKS {
        window.0.pop_front();
    }
    for (e, chain) in &q {
        let prev = seen.0.insert(e, chain.last).flatten();
        if chain.last != prev && chain.last.is_some() {
            if let Some((a, o)) = chain.last {
                if !matches!(o, actions::Outcome::Success) {
                    log::push("warn", format!("tick {now}: creature {} {} {}", e.index_u32(), name_of(a), outcome_label(o)));
                }
            }
        }
    }
    seen.0.retain(|e, _| q.get(*e).is_ok());

    let Some(e) = sel.0 else {
        strip.owner = None;
        strip.ids.clear();
        strip.last_step = None;
        return;
    };
    if strip.owner != Some(e) {
        strip.owner = Some(e);
        strip.ids.clear();
        strip.last_step = None;
    }
    let Ok((_, chain)) = q.get(e) else { return };
    let id = chain.current_action().map(|a| a.0 as u8).unwrap_or(1);
    strip.ids.push_back(id);
    while strip.ids.len() > WINDOW_TICKS {
        strip.ids.pop_front();
    }
    let step = chain.current.as_ref().map(|r| (r.order.action, r.cursor));
    if step != strip.last_step {
        if let Some(prev) = strip.last_step {
            log::push("info", format!("tick {now}: creature {} disable {}#{}", e.index_u32(), name_of(prev.0), prev.1));
        }
        if let Some((a, c)) = step {
            log::push("info", format!("tick {now}: creature {} enable {}#{}", e.index_u32(), name_of(a), c));
        }
        strip.last_step = step;
    }
}

pub struct ActionsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
}

impl ActionsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(pathfinding::PathfindingPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(ActionsPlugin)
            .insert_resource(Cfg::default())
            .init_resource::<Selected>()
            .init_resource::<Held>()
            .insert_resource(OrderRng(SimRng::from_seed(seed ^ 0x0D)))
            .init_resource::<FoodClock>()
            .init_resource::<Snap>()
            .init_resource::<Window>()
            .init_resource::<Strip>()
            .init_resource::<Seen>()
            .add_systems(
                FixedUpdate,
                (snapshot_system, food_system, orders_system)
                    .chain()
                    .in_set(TickSet::Behaviour)
                    .before(ActionSet::Attach),
            )
            .add_systems(FixedUpdate, death_system.after(StatsSet::Health))
            .add_systems(FixedUpdate, poop_system.after(ActionSet::Apply))
            .add_systems(FixedUpdate, (decay_system, history_system).after(ActionSet::Apply));
        let mut host = ActionsHost { app, resumed: true, n, seed };
        host.respawn(n, seed);
        host
    }

    /// From the top bar's respawn (the page keeps its own N slider).
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.clamp(MIN_CREATURES, MAX_CREATURES);
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        *world.resource_mut::<Selected>() = Selected(None);
        *world.resource_mut::<Held>() = Held(None);
        *world.resource_mut::<Strip>() = Strip::default();
        *world.resource_mut::<Seen>() = Seen::default();
        world.resource_mut::<Window>().0.clear();
        *world.resource_mut::<OrderRng>() = OrderRng(SimRng::from_seed(seed ^ 0x0D));
        let cfg = *world.resource::<Cfg>();
        spawn_scenery(world, seed);
        spawn_creatures(world, n, seed, &cfg);
        log::push("info", format!("actions: {n} creatures, seed {seed}"));
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Left click: the nearest creature becomes the selection.
    pub fn select(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut best: Option<(f32, Entity)> = None;
        let mut q = w.query_filtered::<(Entity, &Transform2), With<ActionChain>>();
        for (e, t) in q.iter(w) {
            let d = t.pos.distance(p);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, e));
            }
        }
        *w.resource_mut::<Selected>() = Selected(best.map(|(_, e)| e));
        if let Some((_, e)) = best {
            log::push("info", format!("actions: selected creature {}", e.index_u32()));
        }
    }

    /// Right click: clear the selection and release a manually ordered creature.
    pub fn deselect(&mut self) {
        let w = self.app.world_mut();
        *w.resource_mut::<Selected>() = Selected(None);
        *w.resource_mut::<Held>() = Held(None);
    }

    /// Manual order for the selected creature. mode: "push", "force" or "cancel". Random orders pause for it.
    pub fn manual(&mut self, action: u32, x: f32, y: f32, mode: &str) {
        let w = self.app.world_mut();
        let Some(e) = w.resource::<Selected>().0 else {
            log::push("warn", "actions: select a creature first");
            return;
        };
        *w.resource_mut::<Held>() = Held(Some(e));
        let order = Order {
            action: ActionId(action as u16),
            target: Some(Target { pos: Vec2::new(x, y), layer: Layer::Ground, mask: ColorMask::EMPTY }),
        };
        let Some(mut chain) = w.get_mut::<ActionChain>(e) else { return };
        match mode {
            "force" => {
                chain.force(order);
                log::push("info", format!("manual force: creature {} {}", e.index_u32(), name_of(order.action)));
            }
            "cancel" => {
                chain.cancel();
                log::push("info", format!("manual cancel: creature {}", e.index_u32()));
            }
            _ => {
                if !chain.push(order) {
                    log::push("warn", format!("manual push: creature {} queue is full", e.index_u32()));
                }
            }
        }
    }

    /// Shift click: a food dot at the point.
    pub fn drop_food(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let cfg = *w.resource::<Cfg>();
        w.spawn((
            Transform2 { pos: Vec2::new(x, y), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(WEED),
            Edible { nutrition: cfg.food_nutrition },
        ));
        log::push("info", format!("actions: food at ({x:.1}, {y:.1}) m"));
    }

    /// Live config: queue threshold, interrupt chance per sim s, bite power scale, bite interval, food rate and nutrition.
    pub fn set_config(&mut self, queue_below: u32, interrupt: f32, power: f32, bite_interval: f32, food_rate: f32, food_nutrition: f32) {
        let w = self.app.world_mut();
        let cfg = Cfg {
            queue_below: queue_below.clamp(1, 4) as usize,
            interrupt: interrupt.clamp(0.0, 5.0),
            power: power.clamp(0.1, 5.0),
            bite_interval: bite_interval.clamp(0.1, 5.0),
            food_rate: food_rate.clamp(0.0, 20.0),
            food_nutrition: food_nutrition.clamp(1.0, 100.0),
        };
        *w.resource_mut::<Cfg>() = cfg;
        let mut q = w.query::<(&Base, &mut ActionRates)>();
        for (b, mut r) in q.iter_mut(w) {
            *r = ActionRates { bite_power: b.0.bite_power * cfg.power, bite_interval: cfg.bite_interval, ..b.0.clone() };
        }
    }

    /// Page numbers for the metrics box, merged into the top bar's status.
    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let cur = *w.resource::<ActionsMetrics>();
        let window: Vec<ActionsMetrics> = w.resource::<Window>().0.iter().copied().collect();
        let secs = (window.len().max(1)) as f64 / TICK_HZ;
        let mut started = 0u64;
        let mut forced = 0u64;
        let mut canceled = 0u64;
        let mut success = 0u64;
        let mut fail = [0u64; 4];
        let mut bites = 0u64;
        let mut kills = 0u64;
        let mut ms = 0f64;
        for m in window.iter() {
            started += m.started as u64;
            forced += m.forced as u64;
            canceled += m.canceled as u64;
            success += m.success as u64;
            for k in 0..4 {
                fail[k] += m.fail[k] as u64;
            }
            bites += m.bites as u64;
            kills += m.kills as u64;
            ms += m.ms_run + m.ms_bite;
        }
        let mut alive = 0u64;
        let mut q = w.query_filtered::<(), (With<ActionChain>, Without<Dead>)>();
        alive += q.iter(w).count() as u64;
        let food: f32 = w.query::<&Edible>().iter(w).map(|e| e.nutrition).sum();
        let running: serde_json::Map<String, Value> =
            (0..9).map(|i| (NAMES[i].to_string(), json!(cur.running[i]))).collect();
        let per = |n: u64| json!(n as f64 / secs);
        let us = if alive == 0 { Value::Null } else { json!(ms * 1000.0 / (window.len().max(1) as f64 * alive as f64)) };
        json!({
            "alive": alive,
            "running": running,
            "started_s": per(started), "forced_s": per(forced), "canceled_s": per(canceled), "success_s": per(success),
            "fail_s": { "gone": per(fail[0]), "nopath": per(fail[1]), "timeout": per(fail[2]), "unreachable": per(fail[3]) },
            "bites_s": per(bites), "kills_s": per(kills),
            "food": food,
            "ms_run": cur.ms_run, "ms_bite": cur.ms_bite,
            "us_per_creature": us,
        })
    }

    /// Every creature: {x, y, size, c (hex), a (current action id or -1), dead, sel}. Metres.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query::<(Entity, &Transform2, &Render, Option<&ActionChain>, Option<&Dead>)>();
        let rows: Vec<Value> = q
            .iter(w)
            .filter(|(_, _, _, c, _)| c.is_some())
            .map(|(e, t, r, c, d)| {
                json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size,
                    "c": hex_of(r.color().r, r.color().g, r.color().b),
                    "a": c.and_then(|c| c.current_action()).map(|a| a.0 as i32).unwrap_or(-1),
                    "dead": d.is_some(), "sel": Some(e) == sel,
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: stats, the chain (steps, cursor, queue, last outcome), its path and target, the strip.
    pub fn selected(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return Value::Null };
        let (Some(t), Some(chain), Some(s)) = (w.get::<Transform2>(e), w.get::<ActionChain>(e), w.get::<Stats>(e)) else {
            return Value::Null;
        };
        let steps: Vec<String> = chain.current.as_ref().map(|r| r.steps.iter().map(sub_name).collect()).unwrap_or_default();
        let (action, cursor, in_step, target) = match &chain.current {
            Some(r) => (
                json!(name_of(r.order.action)),
                json!(r.cursor),
                json!(r.in_step),
                r.order.target.map(|tg| json!([tg.pos.x, tg.pos.y])).unwrap_or(Value::Null),
            ),
            None => (Value::Null, Value::Null, Value::Null, Value::Null),
        };
        let queue: Vec<&str> = chain.queue.iter().map(|o| name_of(o.action)).collect();
        let last = chain.last.map(|(a, o)| json!({ "action": name_of(a), "outcome": outcome_label(o) })).unwrap_or(Value::Null);
        let path: Vec<Value> = w
            .get::<Path>(e)
            .filter(|p| p.status == PathStatus::Ready)
            .map(|p| p.nodes.iter().skip(p.cursor as usize).map(|n| json!([n.x, n.y])).collect())
            .unwrap_or_default();
        let goal = w.get::<PathRequest>(e).map(|r| json!([r.goal.x, r.goal.y])).unwrap_or(Value::Null);
        let strip: Vec<u8> = w.resource::<Strip>().ids.iter().copied().collect();
        json!({
            "index": e.index_u32(),
            "pos": [t.pos.x, t.pos.y],
            "layer": format!("{:?}", t.layer),
            "stats": s.0,
            "action": action, "cursor": cursor, "in_step": in_step, "target": target,
            "steps": steps, "queue": queue, "last": last,
            "path": path, "goal": goal,
            "strip": strip,
            "held": w.resource::<Held>().0 == Some(e),
        })
    }

    /// RGBA bytes, 256 x 160. mode "species" (the creature colour) or "action" (the current action's colour).
    /// overlay: 0 none, 1 nutrition map (Ground), 2 bite map (hurt, Ground).
    pub fn view(&mut self, mode: &str, overlay: u32) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic: Vec<u8> = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        {
            let nut: &NutritionMap = self.app.world().resource::<NutritionMap>();
            let bites: &BiteMap = self.app.world().resource::<BiteMap>();
            for y in 0..ws.h {
                for x in 0..ws.w {
                    let px = match overlay {
                        1 => {
                            let v = (nut.level3(CollisionLayer::Ground, ln_core::IVec2::new(x as i32, y as i32)) / 20.0).clamp(0.0, 1.0);
                            [(16.0 + 40.0 * v) as u8, (24.0 + 180.0 * v) as u8, (24.0 + 60.0 * v) as u8, 255]
                        }
                        2 => {
                            let v = (bites.hurt[0].get(x, y) / 40.0).clamp(0.0, 1.0);
                            [(16.0 + 220.0 * v) as u8, (24.0 + 30.0 * v) as u8, (24.0 + 30.0 * v) as u8, 255]
                        }
                        _ => DARK,
                    };
                    pic.extend_from_slice(&px);
                }
            }
        }
        let w = self.app.world_mut();
        let mut q = w.query::<(&Transform2, &Render, Option<&ActionChain>)>();
        let mut rows: Vec<(bool, Vec2, f32, [u8; 4])> = Vec::new();
        for (t, r, c) in q.iter(w) {
            let colour = match (mode, c) {
                ("action", Some(ch)) => ch.current_action().map(|a| ACTION_PX[(a.0 as usize).min(8)]).unwrap_or([200, 200, 200, 255]),
                _ => {
                    let c = r.color();
                    [c.r, c.g, c.b, 255]
                }
            };
            rows.push((c.is_some(), t.pos, t.size, colour));
        }
        rows.sort_by_key(|r| r.0);
        for (_, pos, size, colour) in rows {
            for (x, y) in footprint(pos, size, ws).cells() {
                let i = (y as usize * ws.w as usize + x as usize) * 4;
                pic[i..i + 4].copy_from_slice(&colour);
            }
        }
        pic
    }
}

/// Stand-in scenery: 3 logs (MapStatic, rest spots), 4 weed patches on LowerGrass (cover), a rock wall with a gap.
fn spawn_scenery(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x5CE);
    for _ in 0..3 {
        let pos = Vec2::new(rng.range_f32(1.0, WORLD_W_M - 1.0), rng.range_f32(1.0, WORLD_H_M - 1.0));
        world.spawn((Transform2 { pos, size: 12.0, layer: Layer::Ground, rot: 0.0 }, Render::new(LOG_BROWN), MapStatic, Log));
    }
    for _ in 0..4 {
        let pos = Vec2::new(rng.range_f32(1.0, WORLD_W_M - 1.0), rng.range_f32(1.0, WORLD_H_M - 1.0));
        world.spawn((Transform2 { pos, size: rng.range_f32(10.0, 20.0), layer: Layer::LowerGrass, rot: 0.0 }, Render::new(WEED), MapStatic));
    }
    for x in [6.0f32, 8.0, 10.0, 16.0, 18.0, 20.0] {
        spawn_rock(world, Vec2::new(x, 8.0), 12.0, CollisionMask::GROUND);
    }
}

fn spawn_creatures(world: &mut World, n: u32, seed: u64, cfg: &Cfg) {
    let mut rng = SimRng::from_seed(seed);
    for _ in 0..n {
        let colour = Rgba8::rgb(
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
            rng.range_u32(40, 256) as u8,
        );
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let size = rng.range_f32(1.0, 3.0);
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let e = spawn_body(world, pos, size, layer, 1.0, 1.0, 2.0, Vec2::ZERO, colour);
        let stats = Stats([
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(0.0, 60.0),
        ]);
        let bio = Bio {
            max_speed: rng.range_f32(0.4, 1.2),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let rates = random_action_rates(&mut rng, cfg);
        world.entity_mut(e).insert((stats, bio, stat_rates(), Base(rates.clone()), rates));
    }
    for _ in 0..(n / 2).max(10) {
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        world.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(WEED), Edible { nutrition: cfg.food_nutrition }));
    }
}
