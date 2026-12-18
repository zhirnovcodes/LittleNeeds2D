//! DNA tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, PathfindingPlugin, StatsPlugin,
//! ActionsPlugin, DnaPlugin). Creatures of minnow, carp and pike (dna's assets) socialise towards their own kind or
//! wander: a stand-in for the needs crate, as the actions tab does. The page controls N, the seed, the overrides
//! and two stand-ins for the sim's parts: "force socialize" (the males' Social up) and "drop sample" (a male's DNA on
//! a cell). The dna crate sees only its own components and the stats and actions it already reads.

use std::time::Duration;

use actions::chain::{ActionChain, Order, Target};
use actions::ids::SOCIALIZE;
use actions::{ActionSet, ActionsPlugin};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::Children;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::CommandQueue;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use dna::aging::{aged, Age, Aging};
use dna::build::Species;
use dna::founders::{spawn_grown, GodParents, GOD_SPREAD};
use dna::chain::{signature, ChainKind, Dna, Gene};
use dna::genes::{GeneticsGene, MaleGene};
use dna::repro::{Fetus, Fertile, Pregnant};
use dna::species::{load_species, SpeciesId, SpeciesRegistry};
use dna::world::DnaMap;
use dna::{DnaConfig, DnaMetrics, DnaPlugin};
use ln_core::{ActionId, ColorMask, CorePlugin, Layer, Render, SimRng, SimTick, TickSet, Transform2, Vec2, TICK_HZ};
use maps::grid::{footprint, TexRect, WorldSize};
use maps::{CollisionLayer, MapsPlugin};
use pathfinding::PathfindingPlugin;
use physics::PhysicsPlugin;
use serde_json::{json, Value};
use stats::{Dead, Sex, StatKind, Stats, StatsPlugin};

use crate::{despawn_all, hex_of, log};

const DARK: [u8; 4] = [16, 24, 24, 255];
const PREGNANT_PX: [u8; 4] = [255, 127, 191, 255];
const RING_PX: [u8; 4] = [192, 64, 192, 255];
const WANDER: ActionId = ActionId(0);
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;
const MIN_CREATURES: u32 = 10;
const MAX_CREATURES: u32 = 1000;
const SPECIES: [(&str, &str); 3] = [
    ("minnow", include_str!("../../dna/assets/minnow.ron")),
    ("carp", include_str!("../../dna/assets/carp.ron")),
    ("pike", include_str!("../../dna/assets/pike.ron")),
];

/// The creature the page has selected.
#[derive(Resource, Default)]
struct Selected(Option<Entity>);

/// Overrides from the page. None: the DNA's own value. Applied to every Dna in the world when they change.
#[derive(Resource, Default, Clone, Copy)]
struct Overrides {
    match_min: Option<f32>,
    anomaly_chance: Option<f32>,
    anomaly_scale: Option<f32>,
    new_species_chance: Option<f32>,
}

/// The counters at the last frame, for the log lines.
#[derive(Resource, Default)]
struct Seen(DnaMetrics);

/// The idle creatures' orders: a snapshot of positions by species, and the stand-in's own generator.
#[derive(Resource)]
struct OrderRng(SimRng);

#[derive(Resource, Default)]
struct Snap(Vec<(Entity, SpeciesId, Vec2)>);

/// This scene only: sudden death that grows with age, so old creatures make room. The sim has no such system.
/// Death rate per age-second = OLD_AGE_K / lifespan × x^OLD_AGE_POW, x = age / lifespan (not clamped).
/// With K = 4 and POW = 3 the cumulative hazard is x⁴: about 37% reach their lifespan, under 1% reach 1.5×.
const OLD_AGE_K: f32 = 4.0;
const OLD_AGE_POW: i32 = 3;
const OLD_AGE_EVERY: u64 = 15;

#[derive(Resource)]
struct OldAge {
    rng: SimRng,
    deaths: u64,
    seen: u64,
}

pub struct DnaHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
}

impl DnaHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(PathfindingPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(ActionsPlugin)
            .add_plugins(DnaPlugin)
            .init_resource::<Selected>()
            .init_resource::<Overrides>()
            .init_resource::<Seen>()
            .init_resource::<Snap>()
            .insert_resource(OrderRng(SimRng::from_seed(seed ^ 0xD9A)))
            .insert_resource(OldAge { rng: SimRng::from_seed(seed ^ 0x01D), deaths: 0, seen: 0 })
            .add_systems(FixedUpdate, old_age_system.in_set(TickSet::Behaviour).after(ActionSet::Apply))
            .add_systems(FixedUpdate, orders_system.in_set(TickSet::Behaviour).before(ActionSet::Attach))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(33_333_334)));
        let mut host = DnaHost { app, resumed: true, n, seed };
        host.respawn(n, seed);
        host
    }

    /// From the page's own N and seed.
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.clamp(MIN_CREATURES, MAX_CREATURES);
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        let ws = *world.resource::<WorldSize>();
        *world.resource_mut::<Selected>() = Selected(None);
        *world.resource_mut::<DnaMap>() = DnaMap::new(ws);
        *world.resource_mut::<SpeciesRegistry>() = SpeciesRegistry::default();
        *world.resource_mut::<DnaMetrics>() = DnaMetrics::default();
        *world.resource_mut::<Seen>() = Seen::default();
        *world.resource_mut::<OrderRng>() = OrderRng(SimRng::from_seed(seed ^ 0xD9A));
        *world.resource_mut::<OldAge>() = OldAge { rng: SimRng::from_seed(seed ^ 0x01D), deaths: 0, seen: 0 };
        apply_overrides(world, *world.resource::<Overrides>());
        spawn_creatures(world, n, seed);
        log::push("info", format!("dna: {n} creatures, seed {seed}"));
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
        self.log_events();
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Log lines for what happened since the last frame: births, rejections, conceptions, new species.
    fn log_events(&mut self) {
        let world = self.app.world_mut();
        let now = *world.resource::<DnaMetrics>();
        let seen = world.resource::<Seen>().0;
        let (b, r, c) = (now.births - seen.births, now.rejected - seen.rejected, now.conceptions - seen.conceptions);
        if c > 0 {
            log::push("info", format!("conception x{c}"));
        }
        if r > 0 {
            log::push("warn", format!("rejected x{r}: the sample did not match the female"));
        }
        if b > 0 {
            log::push("info", format!("birth x{b}"));
        }
        let reg_len = world.resource::<SpeciesRegistry>().len();
        let seen_species = seen.new_species as usize;
        if now.new_species as usize > seen_species {
            let reg = world.resource::<SpeciesRegistry>();
            let names: Vec<String> = reg
                .iter()
                .skip(reg_len.saturating_sub((now.new_species - seen.new_species) as usize))
                .map(|i| format!("{} (parents {:?})", i.name, i.parents))
                .collect();
            log::push("warn", format!("new species: {}", names.join(", ")));
        }
        world.resource_mut::<Seen>().0 = now;
        let mut old = world.resource_mut::<OldAge>();
        if old.deaths > old.seen {
            log::push("info", format!("died of old age x{}", old.deaths - old.seen));
            old.seen = old.deaths;
        }
    }

    pub fn select(&mut self, x: f32, y: f32) {
        let world = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut best: Option<(f32, Entity)> = None;
        let mut q = world.query_filtered::<(Entity, &Transform2), With<ActionChain>>();
        for (e, t) in q.iter(world) {
            let d = t.pos.distance(p);
            if best.map_or(true, |(bd, _)| d < bd) {
                best = Some((d, e));
            }
        }
        world.resource_mut::<Selected>().0 = best.map(|(_, e)| e);
    }

    pub fn deselect(&mut self) {
        self.app.world_mut().resource_mut::<Selected>().0 = None;
    }

    /// Every male's Social up to at least 95, so they socialise and spray now.
    pub fn force_socialize(&mut self) {
        let world = self.app.world_mut();
        let mut q = world.query::<(&Sex, &mut Stats)>();
        for (sex, mut s) in q.iter_mut(world) {
            if *sex == Sex::Male {
                let v = s.get(StatKind::Social).max(95.0);
                s.set(StatKind::Social, v);
            }
        }
        log::push("info", "force socialize: males' Social to 95");
    }

    /// The selected male's DNA (or the nearest male's) sprayed on the 3x3 texel square around (x, y).
    pub fn drop_sample(&mut self, x: f32, y: f32) {
        let world = self.app.world_mut();
        let sel = world.resource::<Selected>().0;
        let mut males: Vec<(Entity, Vec2)> = Vec::new();
        let mut q = world.query::<(Entity, &Sex, &Transform2)>();
        for (e, sex, t) in q.iter(world) {
            if *sex == Sex::Male {
                males.push((e, t.pos));
            }
        }
        let p = Vec2::new(x, y);
        let chosen = match sel {
            Some(s) if males.iter().any(|(e, _)| *e == s) => Some(s),
            _ => males.iter().min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map(|(e, _)| *e),
        };
        let Some(male) = chosen else {
            log::push("warn", "drop sample: no male on the map");
            return;
        };
        let Some(dna) = dna_of(world, male) else { return };
        let life = MaleGene::from_mat(&dna.mat(ChainKind::Male, 0)).sample_life;
        let now = world.resource::<SimTick>().0;
        let c = ln_core::to_texel(p);
        let rect = TexRect { x0: c.x - 1, y0: c.y - 1, x1: c.x + 2, y1: c.y + 2 };
        let expires = now + ln_core::secs_to_ticks(life) as u64;
        world.resource_mut::<DnaMap>().stamp(dna, rect, CollisionLayer::Ground, expires);
        log::push("info", format!("sample dropped at ({x:.1}, {y:.1}) m"));
    }

    /// Page overrides. Negative means "the DNA's own value".
    pub fn set_overrides(&mut self, match_min: f32, anomaly_chance: f32, anomaly_scale: f32, new_species_chance: f32, age_speed: f32) {
        let opt = |v: f32| if v < 0.0 { None } else { Some(v) };
        let world = self.app.world_mut();
        let ov = Overrides {
            match_min: opt(match_min),
            anomaly_chance: opt(anomaly_chance),
            anomaly_scale: opt(anomaly_scale),
            new_species_chance: opt(new_species_chance),
        };
        *world.resource_mut::<Overrides>() = ov;
        apply_overrides(world, ov);
        world.resource_mut::<DnaConfig>().age_speed = age_speed.max(0.0);
    }

    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let m = *w.resource::<DnaMetrics>();
        let reg_len = w.resource::<SpeciesRegistry>().len();
        let mut per: Vec<(String, u64)> = w.resource::<SpeciesRegistry>().iter().map(|i| (i.name.clone(), 0)).collect();
        let mut alive = 0u64;
        let mut pregnant = 0u64;
        let mut females = 0u64;
        let mut males = 0u64;
        let mut age_sum = 0f64;
        let mut q = w.query_filtered::<(&Species, &Sex, &Age, Has<Pregnant>), Without<Dead>>();
        for (s, sex, age, preg) in q.iter(w) {
            alive += 1;
            age_sum += age.0.max(0.0) as f64;
            if *sex == Sex::Female {
                females += 1;
                pregnant += preg as u64;
            } else {
                males += 1;
            }
            let idx = s.0 .0 as usize;
            if let Some(p) = per.get_mut(idx) {
                p.1 += 1;
            }
        }
        let species: serde_json::Map<String, Value> = per.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let mean_match = if m.takes > 0 { m.match_sum as f64 / m.takes as f64 } else { 0.0 };
        let mean_age = if alive > 0 { age_sum / alive as f64 } else { 0.0 };
        json!({
            "alive": alive, "males": males, "females": females, "pregnant": pregnant,
            "species": species, "species_count": reg_len,
            "sprays": m.sprays, "samples": m.samples_alive, "takes": m.takes, "rejected": m.rejected,
            "conceptions": m.conceptions, "births": m.births, "new_species": m.new_species,
            "mean_match": mean_match, "mean_age_s": mean_age, "ms": m.ms,
            "old_age_deaths": w.resource::<OldAge>().deaths,
            "sim_s": w.resource::<SimTick>().0 as f64 / TICK_HZ,
        })
    }

    /// Every creature: {x, y, size, c (hex), sex, preg, sel}. Metres.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query_filtered::<(Entity, &Transform2, &Render, &Sex, Has<Pregnant>), Without<Dead>>();
        let rows: Vec<Value> = q
            .iter(w)
            .map(|(e, t, r, sex, preg)| {
                json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size,
                    "c": hex_of(r.color().r, r.color().g, r.color().b),
                    "sex": if *sex == Sex::Male { "m" } else { "f" },
                    "preg": preg, "sel": Some(e) == sel,
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: species, sex, age, the aged values against the base, and its chains (kind, tag, 16 values).
    pub fn selected(&mut self) -> Value {
        let world = self.app.world_mut();
        let Some(e) = world.resource::<Selected>().0 else { return Value::Null };
        let Ok(entity) = world.get_entity(e) else { return Value::Null };
        if entity.contains::<Dead>() {
            return Value::Null;
        }
        let sex = world.get::<Sex>(e).copied();
        let age = world.get::<Age>(e).map(|a| a.0);
        let aging = world.get::<Aging>(e).cloned();
        let species = world.get::<Species>(e).map(|s| s.0);
        let names: Vec<String> = world.resource::<SpeciesRegistry>().iter().map(|i| i.name.clone()).collect();
        let dna = dna_of(world, e);
        let (Some(age), Some(aging), Some(dna)) = (age, aging, dna) else { return Value::Null };
        let v = aged(&aging, age);
        let base = aging.base;
        let pos = world.get::<Transform2>(e).map(|t| t.pos).unwrap_or_default();
        let chains: Vec<Value> = dna
            .chains
            .iter()
            .map(|c| json!({ "kind": format!("{:?}", c.kind), "tag": c.tag, "v": c.value.to_cols_array() }))
            .collect();
        json!({
            "pos": [pos.x, pos.y],
            "species": species.and_then(|s| names.get(s.0 as usize).cloned()).unwrap_or_default(),
            "sex": if sex == Some(Sex::Male) { "male" } else { "female" },
            "pregnant": world.get::<Pregnant>(e).is_some(),
            "fertile_in": world.get::<Fertile>(e).map(|f| f.ready_in),
            "age_s": age, "lifespan_s": aging.lifespan,
            "aged": { "size": v.size, "max_speed": v.max_speed, "metabolism": v.metabolism, "recovery": v.recovery, "health_regen": v.health_regen },
            "base": { "size": base.size, "max_speed": base.max_speed, "metabolism": base.metabolism, "recovery": base.recovery, "health_regen": base.health_regen },
            "chains": chains,
        })
    }

    /// RGBA bytes, 256 x 160. Overlay 1: the samples on each texel (slot count, green). Creatures in their colours at
    /// their aged size; pregnant females filled pink; other females ringed.
    pub fn view(&mut self, overlay: u32) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic: Vec<u8> = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        {
            let map = self.app.world().resource::<DnaMap>();
            for y in 0..ws.h {
                for x in 0..ws.w {
                    let px = if overlay == 1 {
                        let n: u32 = map.layers.iter().map(|l| l.get(x, y).iter().filter(|&&s| s != 0).count() as u32).sum();
                        let v = (n as f32 / 4.0).clamp(0.0, 1.0);
                        [(16.0 + 30.0 * v) as u8, (24.0 + 200.0 * v) as u8, (24.0 + 60.0 * v) as u8, 255]
                    } else {
                        DARK
                    };
                    pic.extend_from_slice(&px);
                }
            }
        }
        let w = self.app.world_mut();
        let mut q = w.query_filtered::<(&Transform2, &Render, Option<&Sex>, Has<Pregnant>), Without<Fetus>>();
        let mut rows: Vec<(bool, Vec2, f32, [u8; 4], bool, bool)> = Vec::new();
        for (t, r, sex, preg) in q.iter(w) {
            let c = r.color();
            let female = sex == Some(&Sex::Female);
            rows.push((female, t.pos, t.size, [c.r, c.g, c.b, 255], female && preg, female && !preg));
        }
        rows.sort_by_key(|r| r.0);
        for (_, pos, size, colour, pregnant, ringed) in rows {
            let fp = footprint(pos, size, ws);
            // Always the creature's own colour; the ring says female (purple) or pregnant (pink).
            let paint = colour;
            let ring = if pregnant { Some(PREGNANT_PX) } else if ringed { Some(RING_PX) } else { None };
            for (x, y) in fp.cells() {
                let i = (y as usize * ws.w as usize + x as usize) * 4;
                pic[i..i + 4].copy_from_slice(&paint);
            }
            if let Some(ring_px) = ring {
                for (x, y) in fp.cells() {
                    let edge = x == fp.x0 || x == fp.x1 - 1 || y == fp.y0 || y == fp.y1 - 1;
                    if edge {
                        let i = (y as usize * ws.w as usize + x as usize) * 4;
                        pic[i..i + 4].copy_from_slice(&ring_px);
                    }
                }
            }
        }
        pic
    }
}

/// The Dna child of a creature (not a fetus's: those are skipped).
fn dna_of(world: &World, creature: Entity) -> Option<Dna> {
    let kids = world.get::<Children>(creature)?;
    kids.iter().filter(|c| world.get::<Fetus>(*c).is_none()).find_map(|c| world.get::<Dna>(c)).cloned()
}

/// Writes the page's overrides into the Genetics of every Dna in the world.
fn apply_overrides(world: &mut World, ov: Overrides) {
    if ov.match_min.is_none() && ov.anomaly_chance.is_none() && ov.anomaly_scale.is_none() && ov.new_species_chance.is_none() {
        return;
    }
    let mut q = world.query::<&mut Dna>();
    for mut d in q.iter_mut(world) {
        for c in d.chains.iter_mut().filter(|c| c.kind == ChainKind::Genetics) {
            let mut g = GeneticsGene::from_mat(&c.value);
            if let Some(v) = ov.match_min {
                g.match_min = v;
            }
            if let Some(v) = ov.anomaly_chance {
                g.anomaly_chance = v;
            }
            if let Some(v) = ov.anomaly_scale {
                g.anomaly_scale = v;
            }
            if let Some(v) = ov.new_species_chance {
                g.new_species_chance = v;
            }
            c.value = g.to_mat();
        }
    }
}

/// Every OLD_AGE_EVERY ticks each living creature rolls 1 − exp(−rate × dt) and is despawned on a hit.
/// Its DNA child and any fetus go with it. dt is in age-seconds, so the page's age speed speeds dying up too.
fn old_age_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    cfg: Res<DnaConfig>,
    mut old: ResMut<OldAge>,
    q: Query<(Entity, &Age, &Aging), Without<Dead>>,
) {
    if tick.0 % OLD_AGE_EVERY != 0 {
        return;
    }
    let dt = OLD_AGE_EVERY as f32 / TICK_HZ as f32 * cfg.age_speed;
    let old = &mut *old;
    for (e, age, aging) in &q {
        if aging.lifespan <= 0.0 || age.0 <= 0.0 {
            continue;
        }
        let x = age.0 / aging.lifespan;
        let rate = OLD_AGE_K / aging.lifespan * x.powi(OLD_AGE_POW);
        if old.rng.next_f32() < 1.0 - (-rate * dt).exp() {
            commands.entity(e).despawn();
            old.deaths += 1;
        }
    }
}

/// Idle creatures: 80% socialise towards a same-species creature (its position at the last snapshot), else wander.
fn orders_system(
    tick: Res<SimTick>,
    mut rng: ResMut<OrderRng>,
    mut snap: ResMut<Snap>,
    mut q: Query<(Entity, &Species, &Transform2, &mut ActionChain), Without<Dead>>,
) {
    if tick.0 % 15 != 0 {
        return;
    }
    snap.0.clear();
    for (e, s, t, _) in q.iter() {
        snap.0.push((e, s.0, t.pos));
    }
    for (e, sp, _, mut chain) in q.iter_mut() {
        if !chain.is_idle() {
            continue;
        }
        let mates: Vec<Vec2> = snap.0.iter().filter(|(o, s, _)| *o != e && *s == sp.0).map(|(_, _, p)| *p).collect();
        if !mates.is_empty() && rng.0.next_f32() < 0.8 {
            let p = mates[rng.0.range_u32(0, mates.len() as u32) as usize];
            chain.push(Order { action: SOCIALIZE, target: Some(Target { pos: p, layer: Layer::Ground, mask: ColorMask::EMPTY }) });
        } else {
            chain.push(Order { action: WANDER, target: None });
        }
    }
}

/// Loads the three species into the registry and makes a god mother and god father for each, then spawns N
/// grown founders by turns (children of their species' god parents) with random positions and Social.
fn spawn_creatures(world: &mut World, n: u32, seed: u64) {
    // One god mother and god father per species; every starting creature is their grown child.
    let mut rng = SimRng::from_seed(seed ^ 0xC0DE);
    let mut gods: Vec<GodParents> = Vec::new();
    for (name, text) in SPECIES {
        let d = load_species(text).expect("species file loads");
        let id = world.resource_mut::<SpeciesRegistry>().add_loaded(name, signature(&d));
        gods.push(GodParents::from_species(&d.with_species(id), GOD_SPREAD, &mut rng));
    }
    for k in 0..n {
        let g = &gods[(k as usize) % gods.len()];
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let social = rng.range_f32(30.0, 100.0);
        let mut queue = CommandQueue::default();
        let e = {
            let mut cmd = Commands::new(&mut queue, world);
            spawn_grown(&mut cmd, g, pos, &mut rng)
        };
        queue.apply(world);
        if let Some(mut s) = world.get_mut::<Stats>(e) {
            s.set(StatKind::Social, social);
        }
    }
}
