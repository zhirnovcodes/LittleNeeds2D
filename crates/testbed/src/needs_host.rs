//! Needs tab: its own App (core, maps, physics, vision, stats, needs). Creatures are physics bodies with stats,
//! vision and advertisers. A predator (species 0, on Crowd) hunts the two prey species (on Ground). The stand-in
//! actions below play the part of the actions crate (not built yet): one current action per creature, no chain.
//! Host-only; needs sees only Transform2, VisionResult, Stats, Advertisers and NeedCurves, and writes Decision.

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::TimePlugin;
use lod::{LodSettings, LodState};
use ln_core::{
    ActionId, ColorRange, Curve, CorePlugin, Decision, HueSpan, IVec2, Layer, LayerGroup, LongVisionResult, Render, Rgba8, SimRng,
    SimTick, TickSet, Transform2, Vec2, VisionResult, DT, TEXELS_PER_METRE, TICK_HZ,
};
use maps::{footprint, ColorMap, MapStatic, MapsPlugin, WorldSize};
use needs::{
    color_weight, dist_weight, find_hit, score, stat_weight, urgency, Advertiser, Advertisers, LookFor, NeedCurves, Seen,
    NeedsConfig, NeedsMetrics, NeedsPlugin, NeedsSet,
};
use physics::scenario::spawn_body;
use physics::{MoveIntent, PhysicsPlugin};
use serde_json::{json, Value};
use stats::{on_bite, Bio, DangerFlag, Dangers, Dead, Died, Sex, StatKind, StatRates, Stats, StatsPlugin, StatsSet};
use vision::{Groups, LongRangeVision, NearSightedVision, VisionTarget, VisionTargets};

use crate::lod_host::whole_map;
use crate::vision_host::presence_colour;
use crate::{despawn_all, hex_of, log};

const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const MIN_CREATURES: u32 = 20;
const MAX_CREATURES: u32 = 2000;
const MAX_FOOD: usize = 400;
/// Metres: how close counts as "at the target" for eating, and for sitting down to socialise or rest.
const REACH: f32 = 0.3;
const SIT_REACH: f32 = 0.5;
const FLEE_STEP: f32 = 4.0;
const WANDER_RADIUS: f32 = 4.0;
/// Stand-in effort: Satiety and Energy spent per m/s per second of moving.
const SAT_PER_MS: f32 = 0.4;
const EN_PER_MS: f32 = 0.3;
/// Socialise: Social +10 per s; rest: Energy +10 per s; both for 4 s once there.
const GAIN_PER_S: f32 = 10.0;
const EFFECT_TICKS: u32 = 120;
/// A bite of food: Satiety +25 (and Toilet through the rates).
const FOOD_BITE: f32 = 25.0;
/// Poop dots last 20 s; corpses are drawn grey for 2 s, then despawned.
const DOT_TICKS: u64 = 600;
const CORPSE_TICKS: u64 = 60;
/// Sparkline: the selected creature's last 30 sim s, one code per tick.
const HIST_LEN: usize = 900;
/// Flip rate, interrupts and forced decisions are summed over the last sim second.
const FLOW_LEN: usize = 30;

const WANDER: ActionId = ActionId(0);
const EAT: ActionId = ActionId(1);
const SOCIALIZE: ActionId = ActionId(2);
const REST: ActionId = ActionId(3);
const FLEE: ActionId = ActionId(4);
const SLEEP: ActionId = ActionId(5);
const TOILET: ActionId = ActionId(6);
/// Names in action-id order (the page's legend).
const ACTION_NAMES: [&str; 7] = ["wander", "eat", "socialize", "rest", "flee", "sleep", "toilet"];
/// Display colour per action id.
const ACTION_PX: [[u8; 4]; 7] = [
    [90, 90, 100, 255],
    [255, 138, 61, 255],
    [199, 125, 255, 255],
    [140, 90, 40, 255],
    [255, 64, 64, 255],
    [61, 140, 255, 255],
    [220, 200, 60, 255],
];

const DARK: [u8; 4] = [16, 24, 24, 255];
const PREDATOR: Rgba8 = Rgba8::rgb(200, 60, 60);
const PREY_A: Rgba8 = Rgba8::rgb(220, 200, 60);
const PREY_B: Rgba8 = Rgba8::rgb(60, 90, 230);
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const LOG_BROWN: Rgba8 = Rgba8::rgb(140, 90, 40);
const POOP: Rgba8 = Rgba8::rgb(110, 60, 30);
const GREY: Rgba8 = Rgba8::rgb(120, 120, 120);

// Colour ranges: one hue column each (column_hues), value rows kept apart, so the masks do not overlap.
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

/// Host-only brain: the wander goal, the timer of a sit-down action, and the last action seen.
#[derive(Component)]
struct Brain {
    rng: SimRng,
    wander: Option<Vec2>,
    timer: u32,
    last: ActionId,
}

/// 0 predator, 1 and 2 prey.
#[derive(Component, Clone, Copy)]
struct Species(u8);

#[derive(Component)]
struct Food;

/// A poop dot: brown until `until`, then despawned.
#[derive(Component)]
struct Dot {
    until: u64,
}

/// A creature that died: drawn grey until `until`, then despawned.
#[derive(Component)]
struct Corpse {
    until: u64,
}

/// The action last tick, to count changes (flip rate).
#[derive(Component, Clone, Copy)]
struct LastAction(ActionId);

/// The creature's own `atten` per advertiser, kept while the page's long-range switch raises them.
#[derive(Component)]
struct OwnAtten(Vec<f32>);

#[derive(Resource, Default)]
struct Selected(Option<Entity>);

/// Entities the actions reached this tick: prey to kill (Health 0) and food to remove.
#[derive(Resource, Default)]
struct Effects {
    kills: Vec<Entity>,
    eaten: Vec<Entity>,
}

/// Food dots per sim second.
#[derive(Resource)]
struct FoodRate(f32);

#[derive(Resource)]
struct FoodRng(SimRng);

/// (interrupts, forced, flips) for each of the last FLOW_LEN ticks.
#[derive(Resource, Default)]
struct Flow(VecDeque<[u32; 3]>);

/// The selected creature's action codes, one per tick, newest last.
#[derive(Resource, Default)]
struct Hist {
    owner: Option<Entity>,
    rows: VecDeque<u8>,
}

/// Rates around sane defaults. Per sim second.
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

/// Falling stats use the square curve; Toilet a rising one.
fn curves() -> NeedCurves {
    let rising = Curve::new(&[(0.0, 0.0), (25.0, 0.0625), (50.0, 0.25), (75.0, 0.5625), (100.0, 1.0)]).expect("curve");
    NeedCurves([
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        Curve::square(),
        rising,
    ])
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

/// Predator: eats both prey colours. Prey: eats algae, flees the predator, socialises with its own colour, rests on
/// logs. Everyone self-advertises Sleep and Toilet. Values randomised ±20% per creature.
fn advertisers(species: u8, rng: &mut SimRng) -> Advertisers {
    let mut j = |v: f32| v * rng.range_f32(0.8, 1.2);
    let mut list: Vec<Advertiser> = Vec::new();
    if species == 0 {
        list.push(adv(Some((yellow_range(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, j(40.0)), (StatKind::Toilet, j(5.0))], 3.0, 4, None));
        list.push(adv(Some((blue_range(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, j(40.0)), (StatKind::Toilet, j(5.0))], 3.0, 4, None));
    } else {
        let own = if species == 1 { yellow_range() } else { blue_range() };
        list.push(adv(Some((algae_range(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, j(40.0)), (StatKind::Toilet, j(5.0))], 3.0, 4, None));
        list.push(adv(Some((red_range(), LayerGroup::Higher)), FLEE, &[(StatKind::Safety, j(60.0))], 4.0, 4, None));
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

/// Food dots: spawn at the page's rate (per sim s) up to MAX_FOOD.
fn food_system(
    mut commands: Commands,
    ws: Res<WorldSize>,
    rate: Res<FoodRate>,
    mut rng: ResMut<FoodRng>,
    food: Query<(), With<Food>>,
) {
    if food.iter().count() >= MAX_FOOD {
        return;
    }
    if rng.0.next_f32() < rate.0 / TICK_HZ as f32 {
        let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
        let pos = Vec2::new(rng.0.range_f32(0.5, wm - 0.5), rng.0.range_f32(0.5, hm - 0.5));
        commands.spawn((Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ALGAE), Food));
    }
}

fn dot_system(mut commands: Commands, tick: Res<SimTick>, q: Query<(Entity, &Dot)>) {
    for (e, d) in &q {
        if tick.0 >= d.until {
            commands.entity(e).despawn();
        }
    }
}

fn nearest(list: &[(Entity, Vec2)], p: Vec2, r: f32) -> Option<Entity> {
    list.iter()
        .filter(|(_, q)| q.distance(p) <= r)
        .min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)))
        .map(|(e, _)| *e)
}

/// The stand-in actions: each creature does its Decision. Eat reaches food or prey, Flee runs, Socialize and Rest
/// sit down for 4 s, Sleep stops and gains Energy, Toilet drops a dot, Wander goes to a random point.
fn act_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    mut fx: ResMut<Effects>,
    food_q: Query<(Entity, &Transform2), With<Food>>,
    prey_q: Query<(Entity, &Transform2, &Species), Without<Dead>>,
    mut q: Query<(Entity, &Transform2, &mut Decision, &Bio, &StatRates, &mut Stats, &mut Brain), Without<Dead>>,
) {
    let now = tick.0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let bounds = (Vec2::splat(0.5), Vec2::new(wm - 0.5, hm - 0.5));
    let food: Vec<(Entity, Vec2)> = food_q.iter().map(|(e, t)| (e, t.pos)).collect();
    let prey: Vec<(Entity, Vec2)> = prey_q.iter().filter(|(_, _, s)| s.0 != 0).map(|(e, t, _)| (e, t.pos)).collect();
    let algae = algae_range().to_mask();
    fx.kills.clear();
    fx.eaten.clear();
    for (e, t, mut d, bio, rates, mut s, mut brain) in &mut q {
        let pos = t.pos;
        if brain.last != d.action {
            brain.last = d.action;
            brain.timer = 0;
        }
        let mut goal = pos;
        let mut speed = 0.0f32;
        match d.action {
            EAT => {
                if pos.distance(d.target) > REACH {
                    goal = d.target;
                    speed = bio.max_speed;
                } else if d.target_mask == algae {
                    if let Some(f) = nearest(&food, pos, REACH) {
                        fx.eaten.push(f);
                        on_bite(&mut s, rates, bio, FOOD_BITE);
                    }
                    d.finished = true;
                } else {
                    if let Some(p) = nearest(&prey, pos, REACH) {
                        fx.kills.push(p);
                        on_bite(&mut s, rates, bio, FOOD_BITE);
                    }
                    d.finished = true;
                }
            }
            FLEE => {
                let mut dir = pos - d.target;
                if dir.length_squared() < 1e-6 {
                    dir = Vec2::X;
                }
                goal = (pos + dir.normalize() * FLEE_STEP).clamp(bounds.0, bounds.1);
                speed = bio.max_speed;
            }
            SOCIALIZE | REST => {
                if pos.distance(d.target) > SIT_REACH {
                    goal = d.target;
                    speed = bio.max_speed;
                } else {
                    brain.timer += 1;
                    if brain.timer <= EFFECT_TICKS {
                        let k = if d.action == SOCIALIZE { StatKind::Social } else { StatKind::Energy };
                        s.add(k, GAIN_PER_S * DT);
                    } else {
                        d.finished = true;
                    }
                }
            }
            SLEEP => {
                if s.get(StatKind::Energy) >= 95.0 {
                    d.finished = true;
                } else {
                    s.add(StatKind::Energy, GAIN_PER_S * DT);
                }
            }
            TOILET => {
                s.set(StatKind::Toilet, 0.0);
                commands.spawn((
                    Transform2 { pos, size: 1.0, layer: Layer::Ground, rot: 0.0 },
                    Render::new(POOP),
                    Dot { until: now + DOT_TICKS },
                ));
                d.finished = true;
            }
            _ => {
                let g = match brain.wander {
                    Some(w) if w.distance(pos) >= REACH => w,
                    _ => {
                        let angle = brain.rng.range_f32(0.0, std::f32::consts::TAU);
                        let r = brain.rng.range_f32(0.0, WANDER_RADIUS);
                        (pos + Vec2::from_angle(angle) * r).clamp(bounds.0, bounds.1)
                    }
                };
                brain.wander = Some(g);
                goal = g;
                speed = brain.rng.range_f32(0.2, bio.max_speed.max(0.21));
            }
        }
        if speed > 0.0 {
            s.add(StatKind::Satiety, -SAT_PER_MS * speed * DT);
            s.add(StatKind::Energy, -EN_PER_MS * speed * DT);
        }
        commands.entity(e).insert(MoveIntent { target: goal, speed });
    }
}

/// After the actions: prey reached by a predator get Health 0 (stats then reports Died), eaten food is removed.
fn effects_system(mut commands: Commands, mut fx: ResMut<Effects>, mut stats: Query<&mut Stats>) {
    for e in fx.kills.drain(..) {
        if let Ok(mut s) = stats.get_mut(e) {
            s.set(StatKind::Health, 0.0);
        }
    }
    fx.eaten.sort();
    fx.eaten.dedup();
    for e in fx.eaten.drain(..) {
        commands.entity(e).despawn();
    }
}

/// After the stats: a death is drawn grey and its vision and move are removed.
fn death_system(mut commands: Commands, tick: Res<SimTick>, mut reader: MessageReader<Died>) {
    for d in reader.read() {
        log::push(
            "info",
            format!("tick {}: creature {} died ({:?}) at ({:.1}, {:.1}) m", tick.0, d.entity.index_u32(), d.cause, d.pos.x, d.pos.y),
        );
        commands
            .entity(d.entity)
            .insert((Corpse { until: tick.0 + CORPSE_TICKS }, Render::new(GREY)))
            .remove::<(NearSightedVision, MoveIntent)>();
    }
}

fn corpse_system(mut commands: Commands, tick: Res<SimTick>, q: Query<(Entity, &Corpse)>) {
    for (e, c) in &q {
        if tick.0 >= c.until {
            commands.entity(e).despawn();
        }
    }
}

/// After the needs' score: counts flips, keeps the last second of counts and the selected creature's actions,
/// and logs the interrupts and forced decisions of this tick.
fn flow_system(
    tick: Res<SimTick>,
    metrics: Res<NeedsMetrics>,
    sel: Res<Selected>,
    mut flow: ResMut<Flow>,
    mut hist: ResMut<Hist>,
    mut q: Query<(Entity, &Decision, &mut LastAction)>,
) {
    let mut flips = 0u32;
    if sel.0 != hist.owner {
        hist.owner = sel.0;
        hist.rows.clear();
    }
    for (e, d, mut last) in &mut q {
        if last.0 != d.action {
            flips += 1;
            last.0 = d.action;
        }
        if Some(e) == sel.0 {
            hist.rows.push_back(d.action.0 as u8);
        }
    }
    while hist.rows.len() > HIST_LEN {
        hist.rows.pop_front();
    }
    flow.0.push_back([metrics.interrupts, metrics.forced, flips]);
    while flow.0.len() > FLOW_LEN {
        flow.0.pop_front();
    }
    if metrics.interrupts > 0 {
        log::push("info", format!("tick {}: {} safety interrupts", tick.0, metrics.interrupts));
    }
    if metrics.forced > 0 {
        log::push("info", format!("tick {}: {} forced decisions", tick.0, metrics.forced));
    }
}

pub struct NeedsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
}

impl NeedsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, lod: whole_map().0, ..MapsPlugin::default() })
            .insert_resource(whole_map().1)
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(vision::VisionPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(NeedsPlugin)
            .insert_resource(Selected::default())
            .insert_resource(Effects::default())
            .insert_resource(FoodRate(4.0))
            .insert_resource(FoodRng(SimRng::from_seed(seed ^ 0xF00D)))
            .init_resource::<Flow>()
            .init_resource::<Hist>()
            .add_systems(
                FixedUpdate,
                (food_system, dot_system).in_set(TickSet::Behaviour),
            )
            .add_systems(FixedUpdate, act_system.after(NeedsSet::Score).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, effects_system.after(act_system).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, flow_system.after(NeedsSet::Score).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, (death_system, corpse_system).after(StatsSet::Health));
        // Startup allocates the LOD textures: run it now, so reads before the first tick see the textures.
        app.world_mut().run_schedule(bevy_app::Startup);
        let mut host = NeedsHost { app, resumed: true, n, seed };
        host.respawn(n, seed);
        host
    }

    /// Called from the top bar's respawn with its N and seed (the page's own N is separate).
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.clamp(MIN_CREATURES, MAX_CREATURES);
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        *world.resource_mut::<Selected>() = Selected(None);
        world.resource_mut::<Hist>().rows.clear();
        world.resource_mut::<Hist>().owner = None;
        world.resource_mut::<Flow>().0.clear();
        world.resource_mut::<FoodRng>().0 = SimRng::from_seed(seed ^ 0xF00D);
        spawn_statics(world, seed);
        spawn_creatures(world, n, seed);
        log::push("info", format!("needs: {n} creatures, seed {seed}"));
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Left click: the nearest creature (alive or a corpse) becomes the selection.
    pub fn select(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut best: Option<(f32, Entity)> = None;
        let mut q = w.query_filtered::<(Entity, &Transform2), With<Brain>>();
        for (e, t) in q.iter(w) {
            let d = t.pos.distance(p);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, e));
            }
        }
        *w.resource_mut::<Selected>() = Selected(best.map(|(_, e)| e));
        if let Some((_, e)) = best {
            log::push("info", format!("needs: selected creature {}", e.index_u32()));
        }
    }

    pub fn deselect(&mut self) {
        *self.app.world_mut().resource_mut::<Selected>() = Selected(None);
    }

    /// The level picker: the finest level everywhere on the map (min_shift = 3 - level). The LOD settings change goes
    /// through the settings-changed path, so the textures refill on the next tick.
    pub fn set_level(&mut self, level: u32) {
        let min_shift = 3 - level.min(3) as u8;
        self.app.world_mut().resource_mut::<LodSettings>().min_shift = min_shift;
    }

    /// Long-range vision for the selected creature, out to `cells` cells; off removes it. While it is on, the
    /// advertisers that look for something (except Flee) reach as far as the creature sees: with their own `atten`
    /// of 3 to 4 m, about the near range, a target found only by the long scan scores 0 or close to it.
    pub fn set_long(&mut self, on: bool, cells: u32) {
        let Some(e) = self.app.world().resource::<Selected>().0 else { return };
        let mut ec = self.app.world_mut().entity_mut(e);
        let Some(mut ads) = ec.get::<Advertisers>().cloned() else { return };
        let own: Vec<f32> = match ec.get::<OwnAtten>() {
            Some(o) => o.0.clone(),
            None => ads.0.iter().map(|a| a.atten).collect(),
        };
        let cells = cells.clamp(1, 1000);
        for (a, &own) in ads.0.iter_mut().zip(&own) {
            let far = on && a.look_for.is_some() && a.action != FLEE;
            a.atten = if far { own.max(cells as f32 / TEXELS_PER_METRE) } else { own };
        }
        ec.insert(ads);
        if on {
            ec.insert((LongRangeVision { range: cells as u16, groups: Groups::Both, refine_k: 8 }, OwnAtten(own)));
        } else {
            ec.remove::<OwnAtten>();
            ec.remove::<LongRangeVision>();
            ec.remove::<LongVisionResult>();
        }
    }

    /// Live config from the page: the re-score interval, idle threshold, stickiness, Safety drop, food per sim s.
    pub fn set_config(&mut self, every: u32, idle: f32, stickiness: f32, safety_drop: f32, food: f32) {
        let w = self.app.world_mut();
        *w.resource_mut::<NeedsConfig>() = NeedsConfig {
            every: every.clamp(1, 30),
            idle_threshold: idle.clamp(0.0, 1.0),
            stickiness: stickiness.clamp(0.0, 1.0),
            safety_drop: safety_drop.clamp(1.0, 100.0),
        };
        w.resource_mut::<FoodRate>().0 = food.clamp(0.0, 30.0);
    }

    /// Page numbers for the metrics box, merged into the top bar's status.
    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let m = *w.resource::<NeedsMetrics>();
        let (secs, sums) = {
            let flow = w.resource::<Flow>();
            (flow.0.len() as f64 / TICK_HZ, [0usize, 1, 2].map(|i| flow.0.iter().map(|r| r[i] as f64).sum::<f64>()))
        };
        let per_s = |i: usize| if secs == 0.0 { Value::Null } else { json!(sums[i] / secs) };
        let mut per_action = [0u32; 7];
        let mut alive = 0u32;
        let mut q = w.query_filtered::<&Decision, (With<Brain>, Without<Dead>)>();
        for d in q.iter(w) {
            per_action[(d.action.0 as usize).min(6)] += 1;
            alive += 1;
        }
        let us = if m.scored == 0 { Value::Null } else { json!(m.ms * 1000.0 / m.scored as f64) };
        json!({
            "alive": alive,
            "per_action": per_action.iter().enumerate().map(|(i, n)| (ACTION_NAMES[i].to_string(), json!(n))).collect::<serde_json::Map<String, Value>>(),
            "long_tick": m.long,
            "flips_per_s": per_s(2),
            "interrupts_per_s": per_s(0),
            "forced_per_s": per_s(1),
            "scored_tick": m.scored,
            "wander_tick": m.wander,
            "needs_ms": m.ms,
            "us_per_creature": us,
        })
    }

    /// Every body with a Brain (creatures): position (m), size, colour, flags. For click targets and marks.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query::<(Entity, &Transform2, &Render, &Decision, Option<&Brain>, Option<&Dead>)>();
        let rows: Vec<Value> = q
            .iter(w)
            .filter(|(_, _, _, _, b, _)| b.is_some())
            .map(|(e, t, r, d, _, dead)| {
                json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size,
                    "c": hex_of(r.color().r, r.color().g, r.color().b),
                    "a": d.action.0, "dead": dead.is_some(), "sel": Some(e) == sel,
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: stats, its current decision, the score table per advertiser (colorW, statW, distW,
    /// W, winner, forced, source: near, long, unseen or self) and the action strip. `target_long`: the target
    /// came from the long-range result (its line is drawn dashed).
    pub fn selected(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return Value::Null };
        let (Some(t), Some(s), Some(d), Some(ads), Some(curves), Some(targets)) = (
            w.get::<Transform2>(e),
            w.get::<Stats>(e),
            w.get::<Decision>(e),
            w.get::<Advertisers>(e),
            w.get::<NeedCurves>(e),
            w.get::<VisionTargets>(e),
        ) else {
            return Value::Null;
        };
        let empty = VisionResult::default();
        let seen = Seen { near: w.get::<VisionResult>(e).unwrap_or(&empty), long: w.get::<LongVisionResult>(e) };
        let table: Vec<Value> = ads
            .0
            .iter()
            .map(|a| {
                let found = a.look_for.as_ref().and_then(|lf| find_hit(lf.color.to_mask(), lf.group, targets, seen));
                let hit = found.map(|x| x.0);
                let source = match (a.look_for.is_some(), found) {
                    (false, _) => "self",
                    (true, Some((h, true))) if h.nearest.is_some() => "long",
                    (true, Some((h, false))) if h.nearest.is_some() => "near",
                    _ => "unseen",
                };
                let forced = match (a.force_at, a.deltas.first()) {
                    (Some(f), Some(&(k, _))) => urgency(curves, k, s.get(k)) >= f,
                    _ => false,
                };
                json!({
                    "action": ACTION_NAMES.get(a.action.0 as usize).copied().unwrap_or("?"),
                    "self": a.look_for.is_none(),
                    "source": source,
                    "colorW": color_weight(a, hit),
                    "statW": stat_weight(a, s, curves),
                    "distW": dist_weight(a, hit),
                    "W": score(a, hit, s, curves),
                    "winner": a.action == d.action,
                    "forced": forced,
                })
            })
            .collect();
        let hist = &w.resource::<Hist>().rows;
        json!({
            "index": e.index_u32(),
            "pos": [t.pos.x, t.pos.y],
            "species": w.get::<Species>(e).map_or(0, |s| s.0),
            "dead": w.get::<Dead>(e).is_some(),
            "action": ACTION_NAMES.get(d.action.0 as usize).copied().unwrap_or("?"),
            "target": [d.target.x, d.target.y],
            "score": d.score,
            "stats": s.0,
            "long_range": w.get::<LongRangeVision>(e).map(|l| l.range),
            "table": table,
            "target_long": target_is_long(w, e),
            "hist": hist.iter().copied().collect::<Vec<u8>>(),
        })
    }

    /// RGBA bytes, 256 x 160. mode "species" (species colours) or "action" (colour of the current action).
    pub fn view(&mut self, mode: &str) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic: Vec<u8> = DARK.iter().copied().cycle().take((ws.w * ws.h * 4) as usize).collect();
        let w = self.app.world_mut();
        let mut q = w.query::<(&Transform2, &Render, Option<&Decision>, Option<&Brain>)>();
        let mut rows: Vec<(bool, Vec2, f32, [u8; 4])> = Vec::new();
        for (t, r, d, b) in q.iter(w) {
            let c = r.color();
            let colour = match (mode, d, b) {
                ("action", Some(d), Some(_)) => ACTION_PX[(d.action.0 as usize).min(6)],
                _ => [c.r, c.g, c.b, 255],
            };
            rows.push((b.is_some(), t.pos, t.size, colour));
        }
        // Bodies first, creatures on top.
        rows.sort_by_key(|r| r.0);
        for (_, pos, size, colour) in rows {
            for (x, y) in footprint(pos, size, ws).cells() {
                let i = (y as usize * ws.w as usize + x as usize) * 4;
                pic[i..i + 4].copy_from_slice(&colour);
            }
        }
        pic
    }

    /// RGBA bytes, 256 x 160: the colours vision reads in one group (0 Lower, 1 Higher), at each cell's finest level.
    pub fn map_view(&self, group: u32) -> Vec<u8> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let (map, st) = (w.resource::<ColorMap>(), w.resource::<LodState>());
        let group = if group == 0 { LayerGroup::Lower } else { LayerGroup::Higher };
        let mut pic = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for (x, y) in ws.rect().cells() {
            pic.extend_from_slice(&presence_colour(map.at(st, group, IVec2::new(x as i32, y as i32))));
        }
        pic
    }
}

/// True when the creature's current decision aims at something only its long-range result sees.
fn target_is_long(w: &World, e: Entity) -> bool {
    let (Some(d), Some(targets)) = (w.get::<Decision>(e), w.get::<VisionTargets>(e)) else { return false };
    let empty = VisionResult::default();
    let seen = Seen { near: w.get::<VisionResult>(e).unwrap_or(&empty), long: w.get::<LongVisionResult>(e) };
    !d.target_mask.is_empty() && find_hit(d.target_mask, d.target_layer.group(), targets, seen).is_some_and(|(_, long)| long)
}

/// Three logs (+ on Ground, MapStatic): the rest spots for prey.
fn spawn_statics(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x106);
    for _ in 0..3 {
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        world.spawn((
            Transform2 { pos, size: rng.range_f32(8.0, 14.0), layer: Layer::Ground, rot: 0.0 },
            Render::new(LOG_BROWN),
            MapStatic,
        ));
    }
}

/// n creatures: species 0 is the predator (on Crowd, one in three), the others prey on Ground.
fn spawn_creatures(world: &mut World, n: u32, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    for i in 0..n {
        let species = rng.range_u32(0, 3) as u8;
        let layer = if species == 0 { Layer::Crowd } else { Layer::Ground };
        let size = rng.range_f32(1.0, 3.0);
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let sex = if rng.next_f32() < 0.5 { Sex::Male } else { Sex::Female };
        let bio = Bio {
            max_speed: rng.range_f32(0.2, 1.0),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let mut rates = random_rates(&mut rng);
        if species == 0 {
            // The predator is solitary: it has no Socialize advertiser, so its Social must not decay (stats: 0 for
            // solitary species), or it sits at 0 and males lose Health to loneliness.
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
            Brain { rng: SimRng::derive(seed, i), wander: None, timer: 0, last: WANDER },
            LastAction(WANDER),
        ));
        if species != 0 {
            // Prey: the predator colour is vision target 0 and a danger, so stats lowers Safety when one is in
            // view (without it Safety stays at 100 and Flee never scores). Needs' attach reuses this target.
            let mut targets = VisionTargets::default();
            targets.0.push(VisionTarget { mask: red_range().to_mask(), group: LayerGroup::Higher });
            let mut dangers = Dangers::default();
            dangers.0.push(DangerFlag { target: 0, value: rng.range_f32(60.0, 85.0), atten: rng.range_f32(3.0, 5.0) });
            world.entity_mut(e).insert((targets, dangers));
        }
    }
}
