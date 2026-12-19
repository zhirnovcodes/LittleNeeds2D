//! AI tab: its own App, the full loop: core, maps, physics, pathfinding, vision, stats, needs, actions and
//! need_based_ai. Creatures in three species (species 0 hunts the others), as on the Needs tab, but nothing
//! stands in for the actions: needs scores, the bridge orders, the chain runs. Host-only stand-ins: a grey
//! corpse with Edible where a creature died, a brown poop where a SpawnRequest says, food dots that respawn.

use std::collections::{HashMap, VecDeque};

use actions::bite::{SpawnKind, SpawnRequest};
use actions::ids::{ATTACK, EAT, FLEE, REST, SLEEP, SOCIALIZE, TOILET};
use actions::sub::Sub;
use actions::{ActionChain, ActionRates, ActionsConfig, ActionsMetrics, ActionsPlugin, Order, Outcome, Target};
use bevy_app::{App, FixedUpdate, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    ActionId, ColorMask, ColorRange, Curve, CorePlugin, Decision, HueSpan, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick,
    TickSet, Transform2, Vec2, VisionResult, DT, TICK_HZ,
};
use maps::{footprint, Edible, MapStatic, MapsPlugin, WorldSize};
use need_based_ai::{NeedAiConfig, NeedAiMetrics, NeedAiParams, NeedAiState, NeedBasedAiPlugin};
use needs::{
    color_weight, dist_weight, find_hit, score, stat_weight, urgency, Advertiser, Advertisers, LookFor, NeedCurves, NeedsConfig,
    NeedsMetrics, NeedsPlugin, NeedsState,
};
use pathfinding::{Path, PathfindingPlugin};
use physics::scenario::spawn_body;
use physics::PhysicsPlugin;
use serde_json::{json, Value};
use stats::{Bio, DangerFlag, Dangers, Dead, DeathCause, Died, Sex, StatKind, StatRates, Stats, StatsPlugin, StatsSet};
use vision::{Groups, NearSightedVision, VisionPlugin, VisionTarget, VisionTargets};

use crate::{despawn_all, log};

const TICK_NS: u64 = 33_333_334;
const DARK: [u8; 4] = [16, 24, 24, 255];
const PREDATOR: Rgba8 = Rgba8::rgb(200, 60, 60);
const PREY_A: Rgba8 = Rgba8::rgb(220, 200, 60);
const PREY_B: Rgba8 = Rgba8::rgb(60, 90, 230);
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const WEED: Rgba8 = Rgba8::rgb(40, 200, 40);
const LOG_BROWN: Rgba8 = Rgba8::rgb(140, 90, 40);
const POOP: Rgba8 = Rgba8::rgb(110, 60, 30);
const GREY: Rgba8 = Rgba8::rgb(120, 120, 120);
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const MIN_CREATURES: u32 = 20;
const MAX_CREATURES: u32 = 2000;
const MAX_FOOD: usize = 400;
/// Corpse and poop decay: 30 s and 20 s.
const CORPSE_TICKS: u64 = 900;
const POOP_TICKS: u64 = 600;
const CORPSE_NUTRITION: f32 = 40.0;
const POOP_NUTRITION: f32 = 5.0;
const FOOD_NUTRITION: f32 = 40.0;
/// The strip keeps 30 sim s of the selected creature.
const STRIP_LEN: usize = 900;
/// Action names by ActionId (0 wander, 1 idle, 2 eat, 3 attack, 4 flee, 5 rest, 6 socialize, 7 toilet, 8 sleep).
const NAMES: [&str; 9] = ["wander", "idle", "eat", "attack", "flee", "rest", "socialize", "toilet", "sleep"];
/// Legend colours: the nine actions, then strip codes 9 idle, 10 a start right after a cancelled action, 11 a start
/// after a failure.
const CODE_PX: [[u8; 4]; 12] = [
    [120, 120, 120, 255],
    [240, 240, 240, 255],
    [255, 138, 61, 255],
    [255, 96, 180, 255],
    [255, 64, 64, 255],
    [140, 90, 40, 255],
    [199, 125, 255, 255],
    [220, 200, 60, 255],
    [61, 140, 255, 255],
    [60, 60, 60, 255],
    [255, 255, 255, 255],
    [255, 0, 0, 255],
];

// Colour ranges: one hue column each, value rows kept apart.
fn red_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 1450, max: 120 }), val_min: 192, val_max: 255, include_grey: false }
}
fn yellow_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 220, max: 438 }), val_min: 192, val_max: 255, include_grey: false }
}
fn blue_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 900, max: 1100 }), val_min: 192, val_max: 255, include_grey: false }
}
fn algae_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 445, max: 640 }), val_min: 64, val_max: 255, include_grey: false }
}
fn log_range() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 60, max: 200 }), val_min: 128, val_max: 191, include_grey: false }
}

#[derive(Component, Clone, Copy)]
struct Species(u8);

/// A stand-in body that decays at `until` (a corpse, a poop).
#[derive(Component)]
struct Decay {
    until: u64,
}

#[derive(Resource, Default)]
struct Selected(Option<Entity>);

#[derive(Resource)]
struct FoodRate(f32);

#[derive(Resource)]
struct FoodRng(SimRng);

/// Whether each creature gets a random NeedAiParams margin at spawn (applies on respawn).
#[derive(Resource, Default)]
struct PerCreature(bool);

/// This sim second's counts, and the last full second as rates.
#[derive(Resource, Default)]
struct Acc {
    ticks: u64,
    started: u32,
    preempted: u32,
    forced: u32,
    timed_out: u32,
    dropped: u32,
    kept: u32,
    deaths_health: u32,
    deaths_starved: u32,
    skipped: [u32; 7],
    cancel_timeouts: u32,
    bites: u32,
    ms_needs: f64,
    ms_bridge: f64,
    ms_actions: f64,
    scored: u64,
    last: Option<Value>,
}

/// The selected creature's last 30 s: one code per tick (see CODE_PX).
#[derive(Resource, Default)]
struct Strip(VecDeque<u8>);

/// Last known running action and priority of every creature, to log the preempts and forces.
#[derive(Resource, Default)]
struct Watch(HashMap<Entity, (ActionId, f32)>);

#[derive(Resource, Default)]
struct Events(VecDeque<String>);

fn random_rates(rng: &mut SimRng) -> StatRates {
    StatRates {
        safety_recover: rng.range_f32(2.0, 6.0),
        social_decay: rng.range_f32(0.0, 0.3),
        toilet_fill: rng.range_f32(0.5, 2.0),
        toilet_per_bite: rng.range_f32(10.0, 25.0),
        health_regen: rng.range_f32(0.2, 1.0),
        starve_below: 30.0,
        starve_curve: Curve::new(&[(0.0, 0.15), (30.0, 0.0), (100.0, 0.0)]).expect("valid curve"),
        lonely_below: rng.range_f32(20.0, 50.0),
        lonely_health_loss: rng.range_f32(0.1, 0.5),
    }
}

fn random_actions(rng: &mut SimRng) -> ActionRates {
    let mut j = |v: f32| v * rng.range_f32(0.8, 1.2);
    ActionRates {
        walk_frac: 0.4,
        satiety_move: j(0.2),
        energy_move: j(0.15),
        idle_satiety: j(0.03),
        idle_energy: j(0.01),
        sleep_satiety: j(0.03),
        bite_energy: j(0.3),
        bite_toilet: j(2.0),
        poop_energy: j(1.0),
        sleep_gain: j(12.0),
        social_gain: j(6.0),
        bite_power: j(20.0),
        bite_size: 1,
        bite_interval: j(0.5),
        spray_social: 0.0,
        spray_every: 2.0,
    }
}

/// Falling stats use the square curve; Toilet a rising one.
fn curves() -> NeedCurves {
    let rising = Curve::new(&[(0.0, 0.0), (25.0, 0.0625), (50.0, 0.25), (75.0, 0.5625), (100.0, 1.0)]).expect("curve");
    NeedCurves([Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), rising])
}

fn adv(look: Option<(ColorRange, LayerGroup)>, action: ActionId, deltas: &[(StatKind, f32)], atten: f32, full: u16, force: Option<f32>) -> Advertiser {
    Advertiser {
        look_for: look.map(|(color, group)| LookFor { color, group }),
        action,
        deltas: deltas.iter().copied().collect(),
        atten,
        full_count: full,
        force_at: force,
    }
}

/// Predator: hunts both prey colours. Prey: eats algae, flees the predator, socialises with its own colour, rests
/// on logs. Everyone self-advertises Sleep and Toilet. Values randomised ±20% per creature.
fn advertisers(species: u8, rng: &mut SimRng) -> Advertisers {
    let mut j = |v: f32| v * rng.range_f32(0.8, 1.2);
    let mut list: Vec<Advertiser> = Vec::new();
    if species == 0 {
        list.push(adv(Some((yellow_range(), LayerGroup::Lower)), ATTACK, &[(StatKind::Satiety, j(40.0))], 6.0, 4, None));
        list.push(adv(Some((blue_range(), LayerGroup::Lower)), ATTACK, &[(StatKind::Satiety, j(40.0))], 6.0, 4, None));
    } else {
        let own = if species == 1 { yellow_range() } else { blue_range() };
        list.push(adv(Some((algae_range(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, j(40.0)), (StatKind::Toilet, j(5.0))], 3.0, 4, None));
        list.push(adv(Some((red_range(), LayerGroup::Higher)), FLEE, &[(StatKind::Safety, j(60.0))], 4.0, 4, Some(0.8)));
        list.push(adv(Some((own, LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, j(40.0))], 3.0, 4, None));
        list.push(adv(Some((log_range(), LayerGroup::Lower)), REST, &[(StatKind::Energy, j(50.0))], 4.0, 12, None));
    }
    list.push(adv(None, SLEEP, &[(StatKind::Energy, j(60.0))], 0.0, 0, Some(0.9)));
    list.push(adv(None, TOILET, &[(StatKind::Toilet, -100.0)], 0.0, 0, Some(0.95)));
    Advertisers(list.into_iter().collect())
}

fn species_colour(s: u8) -> Rgba8 {
    match s {
        0 => PREDATOR,
        1 => PREY_A,
        _ => PREY_B,
    }
}

fn sub_name(s: &Sub) -> &'static str {
    match s {
        Sub::MoveTo { .. } => "moveTo",
        Sub::PathTo { .. } => "pathTo",
        Sub::Bite { .. } => "bite",
        Sub::Sleep { .. } => "sleep",
        Sub::Intercourse { .. } => "socialise",
        Sub::DropPoop { .. } => "drop",
        Sub::Idle { .. } => "idle",
    }
}

fn outcome_label(o: Outcome) -> String {
    match o {
        Outcome::Success => "success".into(),
        Outcome::Canceled => "canceled".into(),
        Outcome::Fail(c) => format!("fail {c:?}").to_lowercase(),
    }
}

fn name_of(id: ActionId) -> &'static str {
    NAMES.get(id.0 as usize).copied().unwrap_or("?")
}

/// Food dots: FoodRate per sim s, up to MAX_FOOD (the page's food slider).
fn food_system(mut commands: Commands, rate: Res<FoodRate>, mut rng: ResMut<FoodRng>, q: Query<&Edible>) {
    if q.iter().count() >= MAX_FOOD {
        return;
    }
    let per_tick = rate.0 * DT;
    let mut n = per_tick.floor() as u32;
    if rng.0.next_f32() < per_tick - per_tick.floor() {
        n += 1;
    }
    for _ in 0..n {
        let pos = Vec2::new(rng.0.range_f32(0.0, WORLD_W_M), rng.0.range_f32(0.0, WORLD_H_M));
        commands.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ALGAE), Edible { nutrition: FOOD_NUTRITION }));
    }
}

/// Stand-in: a grey corpse with Edible where a creature died; the creature goes.
fn death_system(mut commands: Commands, tick: Res<SimTick>, mut died: MessageReader<Died>, mut sel: ResMut<Selected>, mut acc: ResMut<Acc>) {
    for d in died.read() {
        match d.cause {
            DeathCause::Health => acc.deaths_health += 1,
            DeathCause::Starved => acc.deaths_starved += 1,
        }
        commands.spawn((
            Transform2 { pos: d.pos, size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(GREY),
            Edible { nutrition: CORPSE_NUTRITION },
            Decay { until: tick.0 + CORPSE_TICKS },
        ));
        commands.entity(d.entity).despawn();
        if sel.0 == Some(d.entity) {
            sel.0 = None;
        }
    }
}

/// Stand-in: each SpawnRequest of a Poop is a brown poop (food) that decays. Sprays (Dna) are not on this tab.
fn poop_system(mut commands: Commands, tick: Res<SimTick>, mut spawns: MessageReader<SpawnRequest>) {
    for s in spawns.read() {
        if s.kind != SpawnKind::Poop {
            continue;
        }
        commands.spawn((
            Transform2 { pos: s.pos, size: 1.0, layer: s.layer, rot: 0.0 },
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

/// Adds this tick's counts to the second; each full second becomes the rates `last`.
fn metrics_system(needs: Res<NeedsMetrics>, am: Res<ActionsMetrics>, nm: Res<NeedAiMetrics>, mut acc: ResMut<Acc>) {
    acc.ticks += 1;
    acc.started += nm.started;
    acc.preempted += nm.preempted;
    acc.forced += nm.forced;
    acc.timed_out += nm.timed_out;
    acc.dropped += nm.dropped;
    acc.kept += nm.kept;
    acc.bites += am.bites;
    for k in 0..7 {
        acc.skipped[k] += am.skipped[k];
    }
    acc.cancel_timeouts += am.cancel_timeouts;
    acc.ms_needs += needs.ms;
    acc.ms_bridge += nm.ms;
    acc.ms_actions += am.ms_run;
    acc.scored += needs.scored as u64;
    if acc.ticks >= TICK_HZ as u64 {
        let ticks = acc.ticks as f64;
        acc.last = Some(json!({
            "started_s": acc.started,
            "preempted_s": acc.preempted,
            "forced_s": acc.forced,
            "timed_out_s": acc.timed_out,
            "dropped_s": acc.dropped,
            "kept_s": acc.kept,
            "deaths_s": { "health": acc.deaths_health, "starved": acc.deaths_starved },
            "skipped_s": acc.skipped,
            "cancel_timeouts_s": acc.cancel_timeouts,
            "bites_s": acc.bites,
            "ms_needs": acc.ms_needs / ticks,
            "ms_bridge": acc.ms_bridge / ticks,
            "ms_actions": acc.ms_actions / ticks,
            "us_per_creature": if acc.scored == 0 { Value::Null } else { json!(acc.ms_needs * 1000.0 / acc.scored as f64) },
        }));
        *acc = Acc { last: acc.last.take(), ..Acc::default() };
    }
}

/// Logs each preempt and force (a running action replaced while its cancel was in flight), and records the
/// selected creature's strip: the action per tick, with a start after a cancel or a failure marked.
fn watch_system(
    mut watch: ResMut<Watch>,
    mut events: ResMut<Events>,
    mut strip: ResMut<Strip>,
    sel: Res<Selected>,
    tick: Res<SimTick>,
    q: Query<(Entity, &ActionChain, &NeedAiState)>,
) {
    let mut seen: HashMap<Entity, (ActionId, f32)> = HashMap::with_capacity(watch.0.len());
    for (e, chain, st) in &q {
        let now = chain.current_action();
        let prev = watch.0.get(&e).copied();
        if let (Some((old, old_p)), Some(new)) = (prev, now) {
            if old != new {
                if let Some((act, Outcome::Canceled)) = chain.last {
                    if act == old {
                        let line = format!(
                            "tick {}: creature {}: {} -> {} (priority {:.2} -> {:.2})",
                            tick.0,
                            e.index_u32(),
                            name_of(old),
                            name_of(new),
                            old_p,
                            st.priority
                        );
                        log::push("info", line.clone());
                        events.0.push_back(line);
                    }
                }
            }
        }
        if let Some(a) = now {
            seen.insert(e, (a, st.priority));
        }
        if sel.0 == Some(e) {
            let code = match now {
                None => 9u8,
                Some(a) => {
                    let changed = prev.is_none_or(|(o, _)| o != a);
                    match chain.last {
                        Some((_, Outcome::Canceled)) if changed => 10,
                        Some((_, Outcome::Fail(_))) if changed => 11,
                        _ => a.0.min(8) as u8,
                    }
                }
            };
            strip.0.push_back(code);
            if strip.0.len() > STRIP_LEN {
                strip.0.pop_front();
            }
        }
    }
    while events.0.len() > 200 {
        events.0.pop_front();
    }
    watch.0 = seen;
}

pub struct AiHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
}

impl AiHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(PathfindingPlugin)
            .add_plugins(VisionPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(NeedsPlugin)
            .add_plugins(ActionsPlugin)
            .add_plugins(NeedBasedAiPlugin)
            .insert_resource(Selected::default())
            .insert_resource(FoodRate(4.0))
            .insert_resource(FoodRng(SimRng::from_seed(seed ^ 0xF00D)))
            .init_resource::<PerCreature>()
            .init_resource::<Acc>()
            .init_resource::<Strip>()
            .init_resource::<Watch>()
            .init_resource::<Events>()
            .add_systems(FixedUpdate, (food_system, poop_system).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, death_system.after(StatsSet::Health))
            .add_systems(FixedUpdate, (decay_system, metrics_system).in_set(TickSet::Post))
            .add_systems(Last, watch_system)
            .insert_resource(TimeUpdateStrategy::ManualDuration(std::time::Duration::from_nanos(TICK_NS)));
        let mut host = AiHost { app, resumed: true, n, seed };
        host.respawn(n, seed);
        host
    }

    /// From the top bar's respawn (the page keeps its own N slider).
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.clamp(MIN_CREATURES, MAX_CREATURES);
        self.n = n;
        self.seed = seed;
        let per = self.app.world().resource::<PerCreature>().0;
        let world = self.app.world_mut();
        despawn_all(world);
        *world.resource_mut::<Selected>() = Selected(None);
        world.resource_mut::<FoodRng>().0 = SimRng::from_seed(seed ^ 0xF00D);
        world.resource_mut::<Strip>().0.clear();
        world.resource_mut::<Watch>().0.clear();
        world.resource_mut::<Events>().0.clear();
        spawn_scenery(world, seed);
        spawn_creatures(world, n, seed, per);
        log::push("info", format!("ai: {n} creatures, seed {seed}"));
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Left click: the nearest creature within 3 m becomes the selection.
    pub fn select(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut best: Option<(f32, Entity)> = None;
        let mut q = w.query_filtered::<(Entity, &Transform2), With<Species>>();
        for (e, t) in q.iter(w) {
            let d = t.pos.distance(p);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, e));
            }
        }
        if let Some((d, e)) = best {
            if d <= 3.0 {
                w.resource_mut::<Selected>().0 = Some(e);
                w.resource_mut::<Strip>().0.clear();
            }
        }
    }

    pub fn deselect(&mut self) {
        self.app.world_mut().resource_mut::<Selected>().0 = None;
    }

    /// The page's manual order for the selected creature: push, force or cancel.
    pub fn manual(&mut self, action: u32, x: f32, y: f32, mode: &str) {
        let w = self.app.world_mut();
        let Some(e) = w.resource::<Selected>().0 else { return };
        let Some(mut chain) = w.get_mut::<ActionChain>(e) else { return };
        let target = Some(Target { pos: Vec2::new(x, y), layer: Layer::Ground, mask: ColorMask::EMPTY });
        let order = Order { action: ActionId(action as u16), target };
        match mode {
            "force" => chain.force(order),
            "cancel" => chain.cancel(),
            _ => {
                chain.push(order);
            }
        }
    }

    pub fn drop_food(&mut self, x: f32, y: f32) {
        self.app.world_mut().spawn((
            Transform2 { pos: Vec2::new(x, y), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(ALGAE),
            Edible { nutrition: FOOD_NUTRITION },
        ));
    }

    /// The page's sliders: cancel margin, action timeout, track radius, needs every, idle threshold, food rate.
    pub fn set_config(&mut self, margin: f32, timeout: f32, track: f32, every: u32, idle: f32, food: f32) {
        let w = self.app.world_mut();
        {
            let mut c = w.resource_mut::<NeedAiConfig>();
            c.cancel_margin = margin;
            c.action_timeout = timeout;
        }
        w.resource_mut::<ActionsConfig>().track_radius = track;
        {
            let mut n = w.resource_mut::<NeedsConfig>();
            n.every = every;
            n.idle_threshold = idle;
        }
        w.resource_mut::<FoodRate>().0 = food;
    }

    pub fn set_per_creature(&mut self, on: bool) {
        self.app.world_mut().resource_mut::<PerCreature>().0 = on;
    }

    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let am = *w.resource::<ActionsMetrics>();
        let nm = *w.resource::<NeedAiMetrics>();
        let window = w.resource::<Acc>().last.clone().unwrap_or(Value::Null);
        let mut alive = 0u32;
        let mut running = [0u32; 9];
        let mut q = w.query_filtered::<&ActionChain, With<Species>>();
        for c in q.iter(w) {
            alive += 1;
            if let Some(a) = c.current_action() {
                if (a.0 as usize) < 9 {
                    running[a.0 as usize] += 1;
                }
            }
        }
        let by_name: serde_json::Map<String, Value> = NAMES.iter().enumerate().map(|(i, n)| (n.to_string(), json!(running[i]))).collect();
        json!({
            "alive": alive,
            "running": by_name,
            "tick": {
                "started": nm.started, "preempted": nm.preempted, "forced": nm.forced,
                "timed_out": nm.timed_out, "dropped": nm.dropped, "kept": nm.kept,
                "actions_started": am.started, "actions_canceled": am.canceled,
                "actions_success": am.success, "cancel_timeouts": am.cancel_timeouts,
                "ms_run": am.ms_run,
            },
            "window": window,
            "events": w.resource::<Events>().0.iter().rev().take(40).cloned().collect::<Vec<String>>(),
        })
    }

    /// The selected creature: position, species, action and chain, score table, priority, margin, stats, strip.
    pub fn selected(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return Value::Null };
        let (Some(t), Some(s), Some(d), Some(ads), Some(curves), Some(chain), Some(st)) = (
            w.get::<Transform2>(e),
            w.get::<Stats>(e),
            w.get::<Decision>(e),
            w.get::<Advertisers>(e),
            w.get::<NeedCurves>(e),
            w.get::<ActionChain>(e),
            w.get::<NeedAiState>(e),
        ) else {
            return Value::Null;
        };
        let margin = w.get::<NeedAiParams>(e).map_or(w.resource::<NeedAiConfig>().cancel_margin, |p| p.cancel_margin);
        let empty = VisionResult::default();
        let seen = w.get::<VisionResult>(e).unwrap_or(&empty);
        let targets = w.get::<VisionTargets>(e);
        let table: Vec<Value> = ads
            .0
            .iter()
            .map(|a| {
                let hit = match (a.look_for.as_ref(), targets) {
                    (Some(lf), Some(tg)) => find_hit(lf.color.to_mask(), lf.group, tg, needs::Seen { near: seen, long: None }).map(|x| x.0),
                    _ => None,
                };
                let forced = match (a.force_at, a.deltas.first()) {
                    (Some(f), Some(&(k, _))) => urgency(curves, k, s.get(k)) >= f,
                    _ => false,
                };
                json!({
                    "action": name_of(a.action),
                    "self": a.look_for.is_none(),
                    "colorW": color_weight(a, hit),
                    "statW": stat_weight(a, s, curves),
                    "distW": dist_weight(a, hit),
                    "W": score(a, hit, s, curves),
                    "winner": a.action == d.action,
                    "forced": forced,
                })
            })
            .collect();
        let steps: Vec<&str> = chain.current.as_ref().map(|r| r.steps.iter().map(sub_name).collect()).unwrap_or_default();
        let cursor = chain.current.as_ref().map(|r| r.cursor);
        let in_step = chain.current.as_ref().map(|r| r.in_step);
        let target = chain.current.as_ref().and_then(|r| r.order.target).map(|t| [t.pos.x, t.pos.y]);
        let path: Vec<[f32; 2]> = w
            .get::<Path>(e)
            .map(|p| p.nodes.iter().skip(p.cursor as usize).map(|n| [n.x, n.y]).collect())
            .unwrap_or_default();
        let vision_m = w.get::<NearSightedVision>(e).map_or(0.0, |v| v.range as f32 / 10.0);
        let strip: Vec<u8> = w.resource::<Strip>().0.iter().copied().collect();
        json!({
            "index": e.index_u32(),
            "pos": [t.pos.x, t.pos.y],
            "size": t.size,
            "layer": format!("{:?}", t.layer),
            "species": w.get::<Species>(e).map_or(0, |s| s.0),
            "action": chain.current_action().map(name_of),
            "target": target,
            "path": path,
            "vision_m": vision_m,
            "steps": steps,
            "cursor": cursor,
            "in_step": in_step,
            "queue": chain.queue.iter().map(|o| name_of(o.action)).collect::<Vec<&str>>(),
            "pending": chain.pending.map(|o| name_of(o.action)),
            "canceling": chain.canceling,
            "last": chain.last.map(|(a, o)| json!({"action": name_of(a), "outcome": outcome_label(o)})),
            "priority": st.priority,
            "ordered_tick": st.ordered_tick,
            "margin": margin,
            "decision": { "action": name_of(d.action), "score": d.score, "forced": d.forced, "finished": d.finished },
            "table": table,
            "stats": s.0,
            "strip": strip,
            "dead": w.get::<Dead>(e).is_some(),
        })
    }

    /// Creatures by species colour, or by running action; the stand-in bodies as painted.
    pub fn view(&mut self, mode: &str) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic: Vec<u8> = DARK.iter().copied().cycle().take((ws.w * ws.h * 4) as usize).collect();
        let w = self.app.world_mut();
        let mut q = w.query::<(&Transform2, &Render, Option<&ActionChain>, Option<&Species>)>();
        let mut rows: Vec<(bool, Vec2, f32, [u8; 4])> = Vec::new();
        for (t, r, chain, sp) in q.iter(w) {
            let c = r.color();
            let colour = match (mode, chain, sp) {
                ("action", Some(ch), Some(_)) => match ch.current_action() {
                    Some(a) => CODE_PX[(a.0 as usize).min(8)],
                    None => CODE_PX[9],
                },
                _ => [c.r, c.g, c.b, 255],
            };
            rows.push((sp.is_some(), t.pos, t.size, colour));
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

/// Four weed patches (LowerGrass), three logs (MapStatic: rest spots for prey), and food.
fn spawn_scenery(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x5CE);
    for _ in 0..4 {
        let pos = Vec2::new(rng.range_f32(1.0, WORLD_W_M - 1.0), rng.range_f32(1.0, WORLD_H_M - 1.0));
        world.spawn((Transform2 { pos, size: rng.range_f32(10.0, 20.0), layer: Layer::LowerGrass, rot: 0.0 }, Render::new(WEED), MapStatic));
    }
    for _ in 0..3 {
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        world.spawn((Transform2 { pos, size: rng.range_f32(8.0, 14.0), layer: Layer::Ground, rot: 0.0 }, Render::new(LOG_BROWN), MapStatic));
    }
    for _ in 0..(MAX_FOOD / 8) {
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        world.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ALGAE), Edible { nutrition: FOOD_NUTRITION }));
    }
}

/// n creatures in three species; species 0 (the predator) on Crowd, the others on Ground.
fn spawn_creatures(world: &mut World, n: u32, seed: u64, per_creature: bool) {
    let mut rng = SimRng::from_seed(seed);
    for _ in 0..n {
        let species = rng.range_u32(0, 3) as u8;
        let layer = if species == 0 { Layer::Crowd } else { Layer::Ground };
        let size = rng.range_f32(1.0, 3.0);
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let sex = if rng.next_f32() < 0.5 { Sex::Male } else { Sex::Female };
        let bio = Bio {
            max_speed: rng.range_f32(0.4, 1.2),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let mut rates = random_rates(&mut rng);
        if species == 0 {
            // The predator is solitary: Social must not decay, or it sits at 0.
            rates.social_decay = 0.0;
        }
        let stats = Stats([
            rng.range_f32(60.0, 100.0),
            rng.range_f32(70.0, 100.0),
            100.0,
            100.0,
            100.0,
            if species == 0 { 100.0 } else { rng.range_f32(40.0, 100.0) },
            0.0,
        ]);
        let range = rng.range_u32(15, 41) as u16;
        let mut actions = random_actions(&mut rng);
        if species == 0 {
            actions.bite_size = 3;
            actions.bite_power = 25.0;
        }
        let ads = advertisers(species, &mut rng);
        let e = spawn_body(world, pos, size, layer, 1.0, 1.0, 2.0, Vec2::ZERO, species_colour(species));
        world.entity_mut(e).insert((
            stats,
            rates,
            bio,
            sex,
            curves(),
            ads,
            Species(species),
            NearSightedVision { range, groups: Groups::Both },
            actions,
            NeedsState { rescore: true, ..Default::default() },
            Decision::default(),
        ));
        if per_creature {
            world.entity_mut(e).insert(NeedAiParams { cancel_margin: rng.range_f32(0.1, 0.3) });
        }
        if species != 0 {
            // Prey: the predator colour is vision target 0 and a danger, so Safety falls when one is in view.
            let mut targets = VisionTargets::default();
            targets.0.push(VisionTarget { mask: red_range().to_mask(), group: LayerGroup::Higher });
            let mut dangers = Dangers::default();
            dangers.0.push(DangerFlag { target: 0, value: rng.range_f32(60.0, 85.0), atten: rng.range_f32(3.0, 5.0) });
            world.entity_mut(e).insert((targets, dangers));
        }
    }
}
