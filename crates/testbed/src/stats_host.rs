//! Stats tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, VisionPlugin, StatsPlugin).
//! Creatures are physics bodies with stats, vision and danger targets. The stand-in actions below play the
//! part of the actions crate (not built yet): wander, run from danger, sleep, socialise, poop. They are
//! host-only; the stats crate only sees Stats, StatRates, Bio, Sex and Dangers.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy_app::{App, FixedUpdate};
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::TimePlugin;
use lod::LodState;
use ln_core::{
    texel_centre, ColorMask, Curve, CorePlugin, IVec2, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, TickSet,
    Lod, Transform2, Vec2, VisionHit, VisionResult, DT,
};
use maps::{footprint, ComfortMap, ComfortSource, MapStatic, MapsPlugin, WorldSize};
use physics::scenario::spawn_body;
use physics::{MoveIntent, PhysicsPlugin};
use serde_json::{json, Value};
use stats::{
    on_bite, Bio, DangerFlag, Dangers, Dead, DeathCause, Died, Sex, StatKind, StatRates, Stats, StatsConfig,
    StatsMetrics, StatsPlugin, StatsSet,
};
use vision::{Groups, NearSightedVision, VisionSet, VisionTarget, VisionTargets};

use crate::lod_host::whole_map;
use crate::physics_host::layer_of;
use crate::{despawn_all, hex_of, log};

const DARK: [u8; 4] = [16, 24, 24, 255];
const GREY: Rgba8 = Rgba8::rgb(120, 120, 120);
const BROWN: Rgba8 = Rgba8::rgb(120, 70, 30);
const LOG_BROWN: Rgba8 = Rgba8::rgb(140, 90, 40);
const WEED: Rgba8 = Rgba8::rgb(40, 200, 40);
const BAD: Rgba8 = Rgba8::rgb(70, 40, 50);
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const MIN_CREATURES: u32 = 20;
const MAX_CREATURES: u32 = 2000;
/// Stand-in effort: Satiety and Energy spent per m/s per second of moving.
const SAT_PER_MS: f32 = 0.4;
const EN_PER_MS: f32 = 0.3;
/// Stand-in sleep: starts under this Energy, lasts 5 s, +10 Energy per s.
const SLEEP_BELOW: f32 = 15.0;
const SLEEP_TICKS: u64 = 150;
const SLEEP_GAIN: f32 = 10.0;
/// Stand-in kin: Social +5 per s when a same-layer creature is within 2 m.
const KIN_RANGE: f32 = 2.0;
const KIN_GAIN: f32 = 5.0;
/// Stand-in food: a bite gives this much Satiety, to creatures within 1 m of the drop.
const FOOD_BITE: f32 = 25.0;
const BITE_RANGE: f32 = 1.0;
/// Stand-in poop: at Toilet 0 a brown dot (comfort -0.6) for 20 s.
const DOT_TICKS: u64 = 600;
const DOT_COMFORT: f32 = -0.6;
/// Corpse drawn grey for 2 s, then despawned.
const CORPSE_TICKS: u64 = 60;
/// Metres: a run-away step, and the wander radius.
const FLEE_STEP: f32 = 4.0;
const WANDER_RADIUS: f32 = 4.0;
const ARRIVE: f32 = 0.5;
/// Deaths are counted over the last sim minute.
const MINUTE_TICKS: u64 = 1800;
/// Sparkline: the selected creature's last 30 sim s, one row per tick.
const HIST_LEN: usize = 900;
/// Index order of Stats (and of the page's stat list).
const KINDS: [StatKind; 7] = [
    StatKind::Satiety,
    StatKind::Energy,
    StatKind::Safety,
    StatKind::Health,
    StatKind::Comfort,
    StatKind::Social,
    StatKind::Toilet,
];

/// Host-only brain: rates before scaling, the foes behind each danger flag (same order), wander goal, sleep.
#[derive(Component)]
struct Brain {
    rng: SimRng,
    base: StatRates,
    foes: Vec<Entity>,
    wander: Option<Vec2>,
    sleep_until: Option<u64>,
}

/// A creature that died: drawn grey until `until`, then despawned.
#[derive(Component)]
struct Corpse {
    until: u64,
}

/// A stand-in poop: comfort -0.6 until `until`, then despawned.
#[derive(Component)]
struct Dot {
    until: u64,
}

#[derive(Resource, Default)]
struct Selected(Option<Entity>);

#[derive(Resource)]
struct RateScale(f32);

/// Deaths in the last sim minute, by tick.
#[derive(Resource, Default)]
struct Deaths(VecDeque<(u64, DeathCause)>);

/// The selected creature's stats, one row per tick, newest last.
#[derive(Resource, Default)]
struct Hist {
    owner: Option<Entity>,
    rows: VecDeque<[f32; 7]>,
}

fn cause_label(c: DeathCause) -> &'static str {
    match c {
        DeathCause::Health => "health",
        DeathCause::Starved => "starved",
    }
}

fn random_colour(rng: &mut SimRng) -> Rgba8 {
    Rgba8::rgb(
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
    )
}

/// Rates around sane defaults (scale 1). Rates are per sim second.
fn random_rates(rng: &mut SimRng) -> StatRates {
    StatRates {
        safety_recover: rng.range_f32(2.0, 6.0),
        social_decay: rng.range_f32(0.0, 0.4),
        toilet_fill: rng.range_f32(0.5, 2.0),
        toilet_per_bite: rng.range_f32(10.0, 25.0),
        health_regen: rng.range_f32(0.2, 1.0),
        starve_below: 30.0,
        starve_curve: Curve::new(&[(0.0, 0.15), (30.0, 0.0), (100.0, 0.0)]).expect("valid curve"),
        lonely_below: rng.range_f32(20.0, 50.0),
        lonely_health_loss: rng.range_f32(0.1, 0.5),
    }
}

/// Every rate scaled by k (the scale slider). Starvation shape and thresholds are not scaled.
fn scaled(b: &StatRates, k: f32) -> StatRates {
    StatRates {
        safety_recover: b.safety_recover * k,
        social_decay: b.social_decay * k,
        toilet_fill: b.toilet_fill * k,
        toilet_per_bite: b.toilet_per_bite * k,
        health_regen: b.health_regen * k,
        starve_below: b.starve_below,
        starve_curve: b.starve_curve.clone(),
        lonely_below: b.lonely_below,
        lonely_health_loss: b.lonely_health_loss * k,
    }
}

/// Wander, run from danger, sleep. Each creature's own danger flags drive the run; Energy under 15 starts a sleep.
/// Effort drains Satiety and Energy by speed. Runs after vision has scanned this tick.
fn wander_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    mut q: Query<(Entity, &Transform2, &Bio, &mut Stats, &mut Brain, Option<&Dangers>, Option<&VisionResult>), Without<Dead>>,
) {
    let now = tick.0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let bounds = (Vec2::splat(0.5), Vec2::new(wm - 0.5, hm - 0.5));
    for (e, t, bio, mut s, mut brain, dangers, vis) in &mut q {
        // Nearest danger in view, from the flags' targets.
        let mut threat: Option<(f32, IVec2)> = None;
        if let (Some(d), Some(v)) = (dangers, vis) {
            for f in d.0.iter() {
                let Some(h) = v.hits.get(f.target as usize) else { continue };
                let Some(at) = h.nearest else { continue };
                if threat.is_none_or(|(dist, _)| h.dist < dist) {
                    threat = Some((h.dist, at));
                }
            }
        }
        let sleeping = match brain.sleep_until {
            Some(until) if now < until => true,
            Some(_) => {
                brain.sleep_until = None;
                false
            }
            None => false,
        };

        let (intent, speed) = if let Some((_, at)) = threat {
            brain.sleep_until = None;
            let mut dir = t.pos - texel_centre(at);
            if dir.length_squared() < 1e-6 {
                dir = Vec2::X;
            }
            let goal = (t.pos + dir.normalize() * FLEE_STEP).clamp(bounds.0, bounds.1);
            (MoveIntent { target: goal, speed: bio.max_speed }, bio.max_speed)
        } else if sleeping {
            s.add(StatKind::Energy, SLEEP_GAIN * DT);
            (MoveIntent { target: t.pos, speed: 0.0 }, 0.0)
        } else if s.get(StatKind::Energy) < SLEEP_BELOW {
            brain.sleep_until = Some(now + SLEEP_TICKS);
            log::push("info", format!("tick {now}: creature {} sleeps 5 s (energy {:.0})", e.index_u32(), s.get(StatKind::Energy)));
            (MoveIntent { target: t.pos, speed: 0.0 }, 0.0)
        } else {
            let goal = match brain.wander {
                Some(w) if w.distance(t.pos) >= ARRIVE => w,
                _ => {
                    let g = t.pos + Vec2::from_angle(brain.rng.range_f32(0.0, std::f32::consts::TAU)) * brain.rng.range_f32(0.0, WANDER_RADIUS);
                    g.clamp(bounds.0, bounds.1)
                }
            };
            brain.wander = Some(goal);
            let speed = brain.rng.range_f32(0.2, bio.max_speed.max(0.21));
            (MoveIntent { target: goal, speed }, speed)
        };

        if speed > 0.0 {
            s.add(StatKind::Satiety, -SAT_PER_MS * speed * DT);
            s.add(StatKind::Energy, -EN_PER_MS * speed * DT);
        }
        commands.entity(e).insert(intent);
    }
}

/// Socialise: Social +5 per s while a same-layer creature is within 2 m.
fn kin_system(mut q: Query<(&Transform2, &mut Stats), Without<Dead>>) {
    let pts: Vec<(Vec2, Layer)> = q.iter().map(|(t, _)| (t.pos, t.layer)).collect();
    let cell = |p: Vec2| ((p.x / KIN_RANGE).floor() as i32, (p.y / KIN_RANGE).floor() as i32);
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, (p, _)) in pts.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(i);
    }
    for (i, (_, mut s)) in q.iter_mut().enumerate() {
        let (p, layer) = pts[i];
        let (cx, cy) = cell(p);
        let mut kin = false;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if j != i && pts[j].1 == layer && pts[j].0.distance(p) <= KIN_RANGE {
                        kin = true;
                        break 'search;
                    }
                }
            }
        }
        if kin {
            s.add(StatKind::Social, KIN_GAIN * DT);
        }
    }
}

/// Toilet at 0: a brown dot on the creature's layer, Toilet back to 100.
fn poop_system(mut commands: Commands, tick: Res<SimTick>, mut q: Query<(&Transform2, &mut Stats), Without<Dead>>) {
    let now = tick.0;
    for (t, mut s) in &mut q {
        if s.get(StatKind::Toilet) <= 0.0 {
            s.set(StatKind::Toilet, 100.0);
            commands.spawn((
                Transform2 { pos: t.pos, size: 1.0, layer: t.layer, rot: 0.0 },
                Render::new(BROWN),
                ComfortSource::new(DOT_COMFORT),
                Dot { until: now + DOT_TICKS },
            ));
            log::push("info", format!("tick {now}: poop at ({:.1}, {:.1}) m", t.pos.x, t.pos.y));
        }
    }
}

fn dot_system(mut commands: Commands, tick: Res<SimTick>, q: Query<(Entity, &Dot)>) {
    for (e, d) in &q {
        if tick.0 >= d.until {
            commands.entity(e).despawn();
        }
    }
}

/// After the stats: each Died is counted, logged, drawn grey, and its vision and move are removed.
fn death_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut reader: MessageReader<Died>,
    mut deaths: ResMut<Deaths>,
) {
    let now = tick.0;
    for d in reader.read() {
        deaths.0.push_back((now, d.cause));
        log::push(
            "info",
            format!("tick {now}: died creature {} by {} at ({:.1}, {:.1}) m", d.entity.index_u32(), cause_label(d.cause), d.pos.x, d.pos.y),
        );
        commands
            .entity(d.entity)
            .insert((Corpse { until: now + CORPSE_TICKS }, Render::new(GREY)))
            .remove::<(NearSightedVision, MoveIntent)>();
    }
    while deaths.0.front().is_some_and(|(t, _)| now.saturating_sub(*t) > MINUTE_TICKS) {
        deaths.0.pop_front();
    }
}

fn corpse_system(mut commands: Commands, tick: Res<SimTick>, q: Query<(Entity, &Corpse)>) {
    for (e, c) in &q {
        if tick.0 >= c.until {
            commands.entity(e).despawn();
        }
    }
}

/// The selected creature's stats each tick (sparkline), and one log line per Safety update.
fn history_system(
    sel: Res<Selected>,
    cfg: Res<StatsConfig>,
    tick: Res<SimTick>,
    mut hist: ResMut<Hist>,
    q: Query<&Stats>,
) {
    let Some(e) = sel.0 else {
        if hist.owner.is_some() {
            hist.owner = None;
            hist.rows.clear();
        }
        return;
    };
    if hist.owner != Some(e) {
        hist.owner = Some(e);
        hist.rows.clear();
    }
    let Ok(s) = q.get(e) else { return };
    hist.rows.push_back(s.0);
    while hist.rows.len() > HIST_LEN {
        hist.rows.pop_front();
    }
    let now = tick.0;
    if now % cfg.safety.max(1) as u64 == 0 {
        let v = s.0;
        log::push(
            "info",
            format!(
                "tick {now}: creature {} sat {:.1} en {:.1} saf {:.1} hp {:.1} com {:.1} soc {:.1} toi {:.1}",
                e.index_u32(),
                v[0],
                v[1],
                v[2],
                v[3],
                v[4],
                v[5],
                v[6]
            ),
        );
    }
}

/// Lerp of two colours by t in 0..=1.
fn lerp_px(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 4] {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), 255]
}

/// Stat colour: red at 0, green at 100.
fn stat_px(v: f32) -> [u8; 4] {
    let t = (v / 100.0).clamp(0.0, 1.0);
    [(255.0 * (1.0 - t)) as u8, (255.0 * t) as u8, 40, 255]
}

/// The App, with all 4 levels over the whole map.
fn build_app(seed: u64) -> App {
    let (settings, viewport) = whole_map();
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, lod: settings, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(vision::VisionPlugin)
        .add_plugins(StatsPlugin)
        .insert_resource(Selected::default())
        .insert_resource(RateScale(1.0))
        .insert_resource(viewport)
        .init_resource::<Deaths>()
        .init_resource::<Hist>()
        .add_systems(
            FixedUpdate,
            (wander_system.after(VisionSet::Scan), kin_system, poop_system, dot_system)
                .in_set(TickSet::Behaviour),
        )
        .add_systems(FixedUpdate, (death_system, corpse_system, history_system).after(StatsSet::Health));
    // Startup allocates the LOD textures: run it now, so reads before the first frame see the textures.
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

pub struct StatsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
    /// The level the comfort map is shown at: 0 or 1 (comfort has no finer level).
    level: u32,
}

impl StatsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut host = StatsHost { app: build_app(seed), resumed: true, n, seed, level: 1 };
        host.respawn(n, seed);
        host
    }

    pub fn set_level(&mut self, level: u32) {
        self.level = level.min(maps::COMFORT_TOP.0 as u32);
    }

    /// Called from the top bar's respawn with its N and seed (the page's own N slider is separate).
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.clamp(MIN_CREATURES, MAX_CREATURES);
        self.n = n;
        self.seed = seed;
        let scale = self.app.world().resource::<RateScale>().0;
        let world = self.app.world_mut();
        despawn_all(world);
        *world.resource_mut::<Selected>() = Selected(None);
        world.resource_mut::<Hist>().rows.clear();
        world.resource_mut::<Hist>().owner = None;
        spawn_statics(world, seed);
        spawn_creatures(world, n, seed, scale);
        log::push("info", format!("stats: {n} creatures, seed {seed}"));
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
            log::push("info", format!("stats: selected creature {}", e.index_u32()));
        }
    }

    pub fn deselect(&mut self) {
        *self.app.world_mut().resource_mut::<Selected>() = Selected(None);
    }

    /// Shift click: a bite of food for every creature within 1 m of (x, y).
    pub fn drop_food(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut q = w.query_filtered::<(Entity, &Transform2, &Bio, &StatRates, &mut Stats), Without<Dead>>();
        let mut bitten = 0u32;
        for (_, t, bio, rates, mut s) in q.iter_mut(w) {
            if t.pos.distance(p) <= BITE_RANGE {
                on_bite(&mut s, rates, bio, FOOD_BITE);
                bitten += 1;
            }
        }
        log::push("info", format!("stats: food at ({x:.1}, {y:.1}) m, {bitten} bites"));
    }

    /// Live config: the seven StatsConfig intervals and the rate scale (0.25 to 4).
    pub fn set_config(&mut self, cfg: [u32; 7], scale: f32) {
        let scale = scale.clamp(0.25, 4.0);
        let w = self.app.world_mut();
        {
            let mut c = w.resource_mut::<StatsConfig>();
            c.safety = cfg[0].clamp(1, 120);
            c.comfort = cfg[1].clamp(1, 120);
            c.social = cfg[2].clamp(1, 120);
            c.toilet = cfg[3].clamp(1, 120);
            c.nutrition = cfg[4].clamp(1, 120);
            c.communication = cfg[5].clamp(1, 120);
            c.health = cfg[6].clamp(1, 120);
        }
        w.resource_mut::<RateScale>().0 = scale;
        let mut q = w.query::<(&Brain, &mut StatRates)>();
        for (b, mut r) in q.iter_mut(w) {
            *r = scaled(&b.base, scale);
        }
    }

    /// Page numbers for the metrics box, merged into the top bar's status.
    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let sm = *w.resource::<StatsMetrics>();
        let now = w.resource::<SimTick>().0;
        let mut sums = [0f64; 7];
        let mut alive = 0u64;
        let mut q = w.query_filtered::<&Stats, Without<Dead>>();
        for s in q.iter(w) {
            for (i, v) in s.0.iter().enumerate() {
                sums[i] += *v as f64;
            }
            alive += 1;
        }
        let deaths = w.resource::<Deaths>();
        let recent = |c: DeathCause| deaths.0.iter().filter(|(t, k)| now.saturating_sub(*t) <= MINUTE_TICKS && *k == c).count();
        let (by_health, by_starved) = (recent(DeathCause::Health), recent(DeathCause::Starved));
        let avg = |i: usize| if alive == 0 { Value::Null } else { json!(sums[i] / alive as f64) };
        let us = if sm.updated == 0 { Value::Null } else { json!(sm.ms * 1000.0 / sm.updated as f64) };
        let scale = w.resource::<RateScale>().0;
        json!({
            "alive": alive,
            "level": self.level,
            "comfort_reads_per_level": sm.comfort_reads_per_level,
            "deaths_min_health": by_health,
            "deaths_min_starved": by_starved,
            "avg": {
                "satiety": avg(0), "energy": avg(1), "safety": avg(2), "health": avg(3),
                "comfort": avg(4), "social": avg(5), "toilet": avg(6),
            },
            "updated": sm.updated,
            "died_tick": sm.died,
            "starved_tick": sm.starved,
            "stats_ms": sm.ms,
            "us_per_creature": us,
            "rate_scale": scale,
        })
    }

    /// Every body with a Transform2 and Render: position (m), size, colour, flags. For click targets and marks.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query::<(Entity, &Transform2, &Render, Option<&Brain>, Option<&Dead>)>();
        let rows: Vec<Value> = q
            .iter(w)
            .filter(|(_, _, _, b, _)| b.is_some())
            .map(|(e, t, r, _, d)| {
                json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size,
                    "c": hex_of(r.color().r, r.color().g, r.color().b),
                    "dead": d.is_some(), "sel": Some(e) == sel,
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: stats, sleep, dangers (lines to the foes, hit or not) and the sparkline.
    pub fn selected(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return Value::Null };
        let (Some(t), Some(s), Some(b), Some(rates)) =
            (w.get::<Transform2>(e), w.get::<Stats>(e), w.get::<Brain>(e), w.get::<StatRates>(e))
        else {
            return Value::Null;
        };
        let hits = w.get::<VisionResult>(e);
        let dangers: Vec<Value> = w
            .get::<Dangers>(e)
            .map(|d| {
                d.0.iter()
                    .map(|f: &DangerFlag| {
                        let foe = b.foes.get(f.target as usize).and_then(|&fe| w.get::<Transform2>(fe));
                        let hit: Option<VisionHit> = hits.and_then(|v: &VisionResult| v.hits.get(f.target as usize).copied());
                        json!({
                            "x": foe.map(|q| q.pos.x), "y": foe.map(|q| q.pos.y),
                            "value": f.value, "atten": f.atten,
                            "in_view": hit.is_some_and(|h| h.nearest.is_some()),
                            "dist": hit.and_then(|h| h.dist.is_finite().then_some(h.dist)),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let hist = &w.resource::<Hist>().rows;
        let spark: Vec<Vec<f32>> = (0..7).map(|k| hist.iter().map(|r| r[k]).collect()).collect();
        json!({
            "index": e.index_u32(),
            "pos": [t.pos.x, t.pos.y],
            "layer": format!("{:?}", t.layer),
            "sex": match w.get::<Sex>(e) { Some(Sex::Male) => "male", Some(Sex::Female) => "female", None => "-" },
            "dead": w.get::<Dead>(e).is_some(),
            "sleeping": b.sleep_until.is_some(),
            "stats": s.0,
            "lonely_below": rates.lonely_below,
            "dangers": dangers,
            "hist": spark,
        })
    }

    /// RGBA bytes, 256 x 160 cells: the comfort map of a layer (0 Ground, 1 Crowd) at the picked level, red -1 to green +1.
    /// Every cell shows the texel that holds it.
    pub fn view(&self, layer: u32) -> Vec<u8> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let map = w.resource::<ComfortMap>();
        let st = w.resource::<LodState>();
        let want = Lod::ALL[self.level as usize];
        let cl = layer_of(layer);
        let mut pic = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let v = map.read_at(st, cl, want, IVec2::new(x, y));
                let grey = [50u8, 50, 56];
                pic.extend_from_slice(&if v < 0.0 { lerp_px(grey, [200, 50, 50], -v) } else { lerp_px(grey, [50, 190, 80], v) });
            }
        }
        pic
    }

    /// RGBA bytes, 256 x 160 cells: the bodies. mode "colour" (species colours) or "stat" (stat = index into KINDS, red 0
    /// to green 100).
    pub fn entities_view(&mut self, mode: &str, stat: u32) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic = DARK.repeat((ws.w * ws.h) as usize);
        let stat = if mode == "stat" { Some(KINDS[(stat as usize).min(6)]) } else { None };
        let w = self.app.world_mut();
        let mut q = w.query::<(&Transform2, &Render, Option<&Stats>, Option<&Dead>)>();
        let mut rows: Vec<(bool, Vec2, f32, [u8; 4], Option<f32>)> = Vec::new();
        for (t, r, s, dead) in q.iter(w) {
            let c = r.color();
            let colour = [c.r, c.g, c.b, 255];
            let value = match (stat, s, dead) {
                (Some(k), Some(s), None) => Some(s.get(k)),
                _ => None,
            };
            rows.push((s.is_some(), t.pos, t.size, colour, value));
        }
        // Bodies without stats first, creatures on top.
        rows.sort_by_key(|r| r.0);
        for (_, pos, size, colour, value) in rows {
            let px = value.map_or(colour, stat_px);
            for (x, y) in footprint(pos, size, ws).cells() {
                let i = (y as usize * ws.w as usize + x as usize) * 4;
                pic[i..i + 4].copy_from_slice(&px);
            }
        }
        pic
    }

}

/// Stand-in comfort patches: logs (+0.8), weed (+0.4) and bad spots (-0.6). Static, so maps bakes them once.
fn spawn_statics(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x51A7);
    for i in 0..3 {
        let layer = if i % 2 == 0 { Layer::Ground } else { Layer::Crowd };
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        world.spawn((
            Transform2 { pos, size: rng.range_f32(8.0, 14.0), layer, rot: 0.0 },
            Render::new(LOG_BROWN),
            ComfortSource::new(0.8),
            MapStatic,
        ));
    }
    for _ in 0..4 {
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        world.spawn((
            Transform2 { pos, size: rng.range_f32(10.0, 20.0), layer: Layer::LowerGrass, rot: 0.0 },
            Render::new(WEED),
            ComfortSource::new(0.4),
            MapStatic,
        ));
    }
    for i in 0..2 {
        let layer = if i % 2 == 0 { Layer::Ground } else { Layer::Crowd };
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        world.spawn((
            Transform2 { pos, size: rng.range_f32(6.0, 10.0), layer, rot: 0.0 },
            Render::new(BAD),
            ComfortSource::new(-0.6),
            MapStatic,
        ));
    }
}

/// n creatures: colour, layer, size, sex, rates, bio, stats, vision range, and 1 or 2 danger flags pointing at
/// other creatures (each flag is a vision target in the same order).
fn spawn_creatures(world: &mut World, n: u32, seed: u64, scale: f32) {
    let mut rng = SimRng::from_seed(seed);
    let mut ids: Vec<Entity> = Vec::with_capacity(n as usize);
    let mut meta: Vec<(Rgba8, LayerGroup)> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let colour = random_colour(&mut rng);
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let size = rng.range_f32(1.0, 3.0);
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let sex = if rng.next_f32() < 0.5 { Sex::Male } else { Sex::Female };
        let base = random_rates(&mut rng);
        let bio = Bio {
            max_speed: rng.range_f32(0.2, 1.0),
            metabolism: rng.range_f32(0.5, 1.5),
            recovery: rng.range_f32(0.5, 1.5),
        };
        let stats = Stats([
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
            rng.range_f32(40.0, 100.0),
        ]);
        let range = rng.range_u32(20, 61) as u16;
        let e = spawn_body(world, pos, size, layer, 1.0, 1.0, 2.0, Vec2::ZERO, colour);
        world.entity_mut(e).insert((
            stats,
            scaled(&base, scale),
            bio,
            sex,
            NearSightedVision { range, groups: Groups::Both },
            Brain { rng: SimRng::derive(seed, i), base, foes: Vec::new(), wander: None, sleep_until: None },
        ));
        ids.push(e);
        meta.push((colour, layer.group()));
    }

    for a in 0..n as usize {
        let k: usize = if n > 2 { rng.range_u32(1, 3) as usize } else { 1 };
        let mut foes: Vec<usize> = Vec::new();
        while foes.len() < k && n > 1 {
            let b = rng.range_u32(0, n) as usize;
            if b != a && !foes.contains(&b) {
                foes.push(b);
            }
        }
        let mut flags = Vec::new();
        let mut targets = Vec::new();
        for (j, &b) in foes.iter().enumerate() {
            flags.push(DangerFlag {
                target: j as u8,
                value: rng.range_f32(40.0, 80.0),
                atten: rng.range_f32(3.0, 8.0),
            });
            targets.push(VisionTarget { mask: ColorMask::of(meta[b].0), group: meta[b].1 });
        }
        let e = ids[a];
        let foe_ids: Vec<Entity> = foes.iter().map(|&b| ids[b]).collect();
        world.entity_mut(e).insert((
            Dangers(flags.into_iter().collect()),
            VisionTargets(targets.into_iter().collect()),
        ));
        world.get_mut::<Brain>(e).expect("creature has a Brain").foes = foe_ids;
    }
}

impl StatsHost {
    /// The selected creature's comfort rect (stats::rules::comfort_rect, as comfort_system reads it) and the
    /// distinct texels under it, each with the level it is read at (its cells' hi level).
    pub fn comfort(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return json!({ "rect": null, "texels": [] }) };
        let Some(t) = w.get::<Transform2>(e) else { return json!({ "rect": null, "texels": [] }) };
        let ring = w.resource::<StatsConfig>().comfort_ring;
        let ws = *w.resource::<WorldSize>();
        let r = stats::rules::comfort_rect(t.pos, t.size, ring, ws);
        let st = w.resource::<LodState>();
        let mut seen = HashSet::new();
        let mut texels = Vec::new();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let cell = IVec2::new(x, y);
                let lod = ComfortMap::level_at(st, cell);
                let tx = lod.texel_of(cell);
                if seen.insert((lod.0, tx.x, tx.y)) {
                    let tr = lod.texel_rect(tx);
                    texels.push(json!({ "x0": tr.x0, "y0": tr.y0, "x1": tr.x1, "y1": tr.y1, "lod": lod.0 }));
                }
            }
        }
        json!({ "rect": [r.x0, r.y0, r.x1, r.y1], "texels": texels })
    }
}
