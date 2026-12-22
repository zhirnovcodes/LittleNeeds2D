//! DNA tab: its own App (TimePlugin, CorePlugin, MapsPlugin with LOD on, PhysicsPlugin, PathfindingPlugin, StatsPlugin,
//! ActionsPlugin, DnaPlugin). Creatures of minnow, carp and pike (dna's assets) socialise towards their own kind or
//! wander: a stand-in for the needs crate, as the actions tab does. The page controls N, the seed, the overrides,
//! the map view, the level and two stand-ins for the sim's parts: "force socialize" and "drop sample". The dna crate
//! sees only its own components and the stats and actions it already reads.
//! Testbed only: the random DNA delete timer and the old-age death live here, never in dna, stats, sim or game.

use std::time::Duration;

use actions::chain::{ActionChain, Order, Target};
use actions::ids::SOCIALIZE;
use actions::{ActionSet, ActionsPlugin};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::CommandQueue;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use dna::aging::{aged, is_mature, Age, Aging};
use dna::build::Species;
use dna::chain::{signature, ChainKind, Dna, Gene};
use dna::founders::{spawn_grown, GodParents, GOD_SPREAD};
use dna::genes::{GeneticsGene, MaleGene, RenderGene};
use dna::repro::{Fertile, Pregnant};
use dna::species::{load_species, SpeciesId, SpeciesRegistry};
use dna::world::{share, DnaMap, Sample};
use dna::{DnaConfig, DnaMetrics, DnaMissing, DnaPlugin, DnaSet};
use ln_core::{ActionId, ColorMask, CorePlugin, IVec2, Layer, Lod, Render, SimRng, SimTick, TickSet, Transform2, Vec2, TICK_HZ};
use lod::{LodSettings, LodState};
use maps::grid::{TexRect, WorldSize};
use maps::{CollisionLayer, MapsPlugin};
use pathfinding::PathfindingPlugin;
use physics::PhysicsPlugin;
use serde_json::{json, Value};
use stats::{Died, Dead, DnaRef, Sex, StatKind, Stats, StatsConfig, StatsMetrics, StatsPlugin, StatsSet};

use crate::lod_host::whole_map;
use crate::{despawn_all, hex_of, log};

const DARK: [u8; 4] = [16, 24, 24, 255];
const GONE: [u8; 4] = [230, 40, 40, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const WANDER: ActionId = ActionId(0);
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

/// The counters at the last frame and the DNA deaths and old-age deaths already logged.
#[derive(Resource, Default)]
struct Seen {
    m: DnaMetrics,
    no_dna: u64,
    old_age: u64,
}

/// The failures of the dna crate since the last frame, as log lines. A line equal to the last one is left out: a female
/// without DNA fails again on every try.
#[derive(Resource, Default)]
struct Failures {
    lines: Vec<String>,
    last: String,
}

/// Deaths from the DNA check, summed over the ticks (the stats crate's count is per tick).
#[derive(Resource, Default)]
struct Tally {
    no_dna: u64,
}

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
}

/// The random DNA delete timer (testbed only). Counted in sim ticks, so it follows the speed and the pause. Each time it
/// fires it despawns the DNA of one random living creature that still has it. The creature is ringed until it dies.
#[derive(Resource)]
struct DnaTimer {
    on: bool,
    every_ticks: u32,
    left: u32,
    rng: SimRng,
    deletes: u64,
    /// Log lines for the page, drained every frame.
    pending: Vec<String>,
}

/// Seconds to ticks, at least 1.
fn ticks_of(seconds: f32) -> u32 {
    (seconds * TICK_HZ as f32).round().max(1.0) as u32
}

impl DnaTimer {
    fn new(seed: u64) -> Self {
        let every = ticks_of(10.0);
        Self { on: true, every_ticks: every, left: every, rng: SimRng::from_seed(seed ^ 0x7DE), deletes: 0, pending: Vec::new() }
    }

    fn reset(&mut self, seed: u64) {
        *self = Self { on: self.on, every_ticks: self.every_ticks, ..Self::new(seed) };
        self.left = self.every_ticks;
    }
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
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, lod: whole_map().0, ..MapsPlugin::default() })
            .insert_resource(whole_map().1)
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(PathfindingPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(ActionsPlugin)
            .add_plugins(DnaPlugin)
            .init_resource::<Selected>()
            .init_resource::<Overrides>()
            .init_resource::<Seen>()
            .init_resource::<Tally>()
            .init_resource::<Failures>()
            .init_resource::<Snap>()
            .insert_resource(OrderRng(SimRng::from_seed(seed ^ 0xD9A)))
            .insert_resource(OldAge { rng: SimRng::from_seed(seed ^ 0x01D), deaths: 0 })
            .insert_resource(DnaTimer::new(seed))
            // Both despawn entities, so they run after every dna system that may still insert on them in this tick.
            .add_systems(FixedUpdate, (timer_system, old_age_system).chain().in_set(TickSet::Behaviour).after(ActionSet::Apply).after(DnaSet::Age))
            .add_systems(FixedUpdate, failures_system.after(StatsSet::Health))
            .add_systems(FixedUpdate, orders_system.in_set(TickSet::Behaviour).before(ActionSet::Attach))
            .add_systems(FixedUpdate, after_health_system.after(StatsSet::Health))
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
        let st = world.resource::<LodState>().clone();
        *world.resource_mut::<Selected>() = Selected(None);
        *world.resource_mut::<DnaMap>() = DnaMap::new(&st);
        *world.resource_mut::<SpeciesRegistry>() = SpeciesRegistry::default();
        *world.resource_mut::<DnaMetrics>() = DnaMetrics::default();
        *world.resource_mut::<Seen>() = Seen::default();
        *world.resource_mut::<Tally>() = Tally::default();
        *world.resource_mut::<Failures>() = Failures::default();
        *world.resource_mut::<OrderRng>() = OrderRng(SimRng::from_seed(seed ^ 0xD9A));
        *world.resource_mut::<OldAge>() = OldAge { rng: SimRng::from_seed(seed ^ 0x01D), deaths: 0 };
        world.resource_mut::<DnaTimer>().reset(seed);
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

    /// Log lines for what happened since the last frame: births, failures, conceptions, new species, timer deletes.
    fn log_events(&mut self) {
        let world = self.app.world_mut();
        let now = *world.resource::<DnaMetrics>();
        let seen = world.resource::<Seen>().m;
        let tally = world.resource::<Tally>().no_dna;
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
        for line in std::mem::take(&mut world.resource_mut::<Failures>().lines) {
            log::push("warn", line);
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
        let seen_no_dna = world.resource::<Seen>().no_dna;
        if tally > seen_no_dna {
            log::push("warn", format!("died of missing DNA x{}", tally - seen_no_dna));
        }
        let pending: Vec<String> = std::mem::take(&mut world.resource_mut::<DnaTimer>().pending);
        for line in pending {
            log::push("warn", line);
        }
        let old = world.resource::<OldAge>().deaths;
        let mut seen_now = world.resource_mut::<Seen>();
        seen_now.m = now;
        seen_now.no_dna = tally;
        if old > seen_now.old_age {
            log::push("info", format!("died of old age x{}", old - seen_now.old_age));
            seen_now.old_age = old;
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

    /// The selected male's DNA (or the nearest male's) sprayed on the 3 x 3 cells around (x, y).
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
        let Some(id) = world.get::<DnaRef>(male).map(|r| r.0) else { return };
        let Some(life) = world.get::<Dna>(id).map(|d| MaleGene::from_mat(&d.mat(ChainKind::Male, 0)).sample_life) else {
            log::push("warn", "drop sample: that male has no DNA");
            return;
        };
        let now = world.resource::<SimTick>().0;
        let c = ln_core::to_texel(p);
        let rect = TexRect { x0: c.x - 1, y0: c.y - 1, x1: c.x + 2, y1: c.y + 2 };
        let expires = now + ln_core::secs_to_ticks(life) as u64;
        let st = world.resource::<LodState>().clone();
        world.resource_mut::<DnaMap>().stamp(&st, id, rect, CollisionLayer::Ground, expires);
        log::push("info", format!("sample dropped at ({x:.1}, {y:.1}) m"));
    }

    /// Remove DNA: despawns only the selected creature's DNA. The health check kills it at its next check.
    pub fn remove_dna(&mut self) {
        let world = self.app.world_mut();
        let Some(e) = world.resource::<Selected>().0 else {
            log::push("warn", "remove DNA: no creature selected");
            return;
        };
        let Some(id) = world.get::<DnaRef>(e).map(|r| r.0) else { return };
        if world.get_entity(id).is_err() {
            log::push("info", format!("remove DNA: creature {e} has no DNA left"));
            return;
        }
        world.despawn(id);
        log::push("warn", format!("creature {e}: DNA {id} removed by hand"));
    }

    /// Kill: despawns the selected creature with its DNA. Its samples turn red.
    pub fn kill(&mut self) {
        let world = self.app.world_mut();
        let Some(e) = world.resource::<Selected>().0 else {
            log::push("warn", "kill: no creature selected");
            return;
        };
        let id = world.get::<DnaRef>(e).map(|r| r.0);
        if world.get_entity(e).is_ok() {
            world.despawn(e);
        }
        world.resource_mut::<Selected>().0 = None;
        log::push("warn", format!("killed creature {e} with its DNA {}", id.map(|d| d.to_string()).unwrap_or("-".into())));
    }

    /// The level picker: that level is the finest everywhere on the map (min_shift = 3 - level). The textures refill
    /// through the settings-changed path.
    pub fn set_level(&mut self, level: u32) {
        let min_shift = 3 - level.min(3) as u8;
        self.app.world_mut().resource_mut::<LodSettings>().min_shift = min_shift;
        log::push("info", format!("dna: level {} is the finest", level.min(3)));
    }

    /// The DNA check's interval, 30 to 600 ticks.
    pub fn set_check(&mut self, ticks: u32) {
        self.app.world_mut().resource_mut::<StatsConfig>().dna_check = ticks.clamp(30, 600);
    }

    /// The random DNA delete timer: on or off, and its interval in sim seconds (1 to 60).
    pub fn set_timer(&mut self, on: bool, seconds: f32) {
        let mut t = self.app.world_mut().resource_mut::<DnaTimer>();
        t.on = on;
        t.every_ticks = ticks_of(seconds.clamp(1.0, 60.0));
        t.left = t.left.min(t.every_ticks).max(1);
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
        let map = w.resource::<DnaMap>();
        let gone = map.iter_samples().filter(|s| w.get_entity(s.dna).is_err()).count();
        let bytes: usize = m.bytes_per_level.iter().sum();
        let species: serde_json::Map<String, Value> = per.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let mean_match = if m.takes > 0 { m.match_sum as f64 / m.takes as f64 } else { 0.0 };
        let mean_age = if alive > 0 { age_sum / alive as f64 } else { 0.0 };
        let timer = w.resource::<DnaTimer>();
        let json = json!({
            "alive": alive, "males": males, "females": females, "pregnant": pregnant,
            "species": species, "species_count": reg_len,
            "sprays": m.sprays, "samples": m.samples_alive, "samples_gone": gone, "takes": m.takes, "rejected": m.rejected,
            "conceptions": m.conceptions, "births": m.births, "new_species": m.new_species,
            "failed_sprays": m.failed_sprays, "failed_takes": m.failed_takes, "missed_takes": m.missed_takes,
            "failed_births": m.failed_births, "no_dna_deaths": w.resource::<Tally>().no_dna,
            "timer_on": timer.on, "timer_deletes": timer.deletes,
            "overflow": m.overflow, "dropped": m.dropped, "dna_kib": bytes as f64 / 1024.0,
            "mean_match": mean_match, "mean_age_s": mean_age, "ms": m.ms,
            "old_age_deaths": w.resource::<OldAge>().deaths,
            "sim_s": w.resource::<SimTick>().0 as f64 / TICK_HZ,
        });
        json
    }

    /// Every creature: {x, y, size, c (hex), sex, preg, sel, ring}. x and y in metres, size in cells. ring: its DNA is gone.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query_filtered::<(Entity, &Transform2, &Render, &Sex, Has<Pregnant>, &DnaRef), Without<Dead>>();
        let rows: Vec<Value> = q
            .iter(w)
            .map(|(e, t, r, sex, preg, dna)| {
                json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size,
                    "c": hex_of(r.color().r, r.color().g, r.color().b),
                    "sex": if *sex == Sex::Male { "m" } else { "f" },
                    "preg": preg, "sel": Some(e) == sel, "ring": w.get::<Dna>(dna.0).is_none(),
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: species, sex, age, the aged values against the base, its DNA id and its chains. A creature
    /// whose DNA is gone is still shown, with dna_missing set and no chains.
    pub fn selected(&self) -> Value {
        let world = self.app.world();
        let Some(e) = world.resource::<Selected>().0 else { return Value::Null };
        let Ok(entity) = world.get_entity(e) else { return Value::Null };
        if entity.contains::<Dead>() {
            return Value::Null;
        }
        let sex = world.get::<Sex>(e).copied();
        let age = world.get::<Age>(e).map(|a| a.0).unwrap_or(0.0);
        let aging = world.get::<Aging>(e).cloned();
        let species = world.get::<Species>(e).map(|s| s.0);
        let names: Vec<String> = world.resource::<SpeciesRegistry>().iter().map(|i| i.name.clone()).collect();
        let dna_id = world.get::<DnaRef>(e).map(|r| r.0);
        let dna = dna_id.and_then(|id| world.get::<Dna>(id));
        let pos = world.get::<Transform2>(e).map(|t| t.pos).unwrap_or_default();
        let chains: Vec<Value> = dna
            .map(|d| {
                d.chains
                    .iter()
                    .map(|c| json!({ "kind": format!("{:?}", c.kind), "tag": c.tag, "v": c.value.to_cols_array() }))
                    .collect()
            })
            .unwrap_or_default();
        let (aged_v, base_v, lifespan) = match &aging {
            Some(a) => {
                let v = aged(a, age);
                let b = a.base;
                (
                    json!({ "size": v.size, "max_speed": v.max_speed, "metabolism": v.metabolism, "recovery": v.recovery, "health_regen": v.health_regen }),
                    json!({ "size": b.size, "max_speed": b.max_speed, "metabolism": b.metabolism, "recovery": b.recovery, "health_regen": b.health_regen }),
                    a.lifespan,
                )
            }
            None => (json!({}), json!({}), 0.0),
        };
        json!({
            "pos": [pos.x, pos.y],
            "species": species.and_then(|s| names.get(s.0 as usize).cloned()).unwrap_or_default(),
            "sex": if sex == Some(Sex::Male) { "male" } else { "female" },
            "pregnant": world.get::<Pregnant>(e).is_some(),
            "fertile_in": world.get::<Fertile>(e).map(|f| f.ready_in),
            "age_s": age, "lifespan_s": lifespan,
            "maturity_s": aging.as_ref().map(|a| a.maturity), "mature": aging.as_ref().map(|a| is_mature(a, age)),
            "dna_id": dna_id.map(|d| d.to_string()), "dna_missing": dna.is_none(),
            "aged": aged_v, "base": base_v,
            "chains": chains,
        })
    }

    /// RGBA bytes of the map, 256 x 160, one pixel per cell at the cell's finest level. mode: 0 father (the newest
    /// sample's father colour, as bright as its share; red when its DNA is gone), 1 value (the sum of the shares, dark to
    /// bright green), 2 none. layer: 0 Ground, 1 Crowd. The selected creature's own samples are outlined in white.
    pub fn view(&self, mode: u32, layer: u32) -> Vec<u8> {
        let world = self.app.world();
        let st = world.resource::<LodState>();
        let map = world.resource::<DnaMap>();
        let ws = st.world;
        let cl = layer_of(layer);
        let mut pic: Vec<u8> = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let cell = IVec2::new(x, y);
                let hi = st.hi_at(cell);
                let t = hi.texel_of(cell);
                let list: Vec<&Sample> = map.samples_in(cl, hi, t).collect();
                let px = match mode {
                    0 => father_px(world, &list, hi, t),
                    1 => value_px(&list, hi, t),
                    _ => DARK,
                };
                pic.extend_from_slice(&px);
            }
        }
        if let Some(id) = selected_dna(world) {
            for s in map.iter_samples().filter(|s| s.dna == id && s.layer == cl) {
                for (x, y) in s.rect.cells() {
                    let edge = x == s.rect.x0 || x == s.rect.x1 - 1 || y == s.rect.y0 || y == s.rect.y1 - 1;
                    if edge && x >= 0 && y >= 0 && (x as u32) < ws.w && (y as u32) < ws.h {
                        let i = (y as usize * ws.w as usize + x as usize) * 4;
                        pic[i..i + 4].copy_from_slice(&WHITE);
                    }
                }
            }
        }
        pic
    }

    /// Hover: the cell's level and, for each sample in its texel at that level (newest first): the DNA id, the species,
    /// the share in percent, the seconds left, and whether the DNA exists.
    pub fn inspect(&self, x: u32, y: u32, layer: u32) -> Value {
        let world = self.app.world();
        let st = world.resource::<LodState>();
        let ws = st.world;
        if x >= ws.w || y >= ws.h {
            return Value::Null;
        }
        let cell = IVec2::new(x as i32, y as i32);
        let hi = st.hi_at(cell);
        let t = hi.texel_of(cell);
        let now = world.resource::<SimTick>().0;
        let map = world.resource::<DnaMap>();
        let reg = world.resource::<SpeciesRegistry>();
        let mut list: Vec<&Sample> = map.samples_in(layer_of(layer), hi, t).collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.stamp));
        let rows: Vec<Value> = list
            .iter()
            .map(|s| {
                let dna = world.get::<Dna>(s.dna);
                let species = dna.and_then(|d| reg.get(d.species)).map(|i| i.name.clone()).unwrap_or_else(|| "?".into());
                json!({
                    "dna": s.dna.to_string(), "species": species,
                    "share": share(s.rect, hi, t) as f64 * 100.0,
                    "seconds_left": (s.expires as f64 - now as f64) / TICK_HZ,
                    "state": if dna.is_some() { "exists" } else { "gone" },
                })
            })
            .collect();
        json!({ "x": x, "y": y, "level": hi.0, "samples": rows })
    }
}

fn layer_of(layer: u32) -> CollisionLayer {
    if layer == 1 { CollisionLayer::Crowd } else { CollisionLayer::Ground }
}

/// The DNA id of the selected creature, alive or not (its DnaRef names it even after the DNA is gone).
fn selected_dna(world: &World) -> Option<Entity> {
    let e = world.resource::<Selected>().0?;
    world.get::<DnaRef>(e).map(|r| r.0)
}

/// Lerp between two 8-bit colours by t.
fn mix_px(a: [u8; 4], b: [u8; 3], t: f32) -> [u8; 4] {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    [l(a[0], b[0]), l(a[1], b[1]), l(a[2], b[2]), 255]
}

/// The father colour view of one texel: the newest sample's father, as bright as its share.
fn father_px(world: &World, list: &[&Sample], hi: Lod, t: IVec2) -> [u8; 4] {
    let Some(s) = list.iter().max_by_key(|s| s.stamp) else { return DARK };
    let v = share(s.rect, hi, t).clamp(0.0, 1.0);
    match world.get::<Dna>(s.dna) {
        Some(d) => {
            let render = RenderGene::from_mat(&d.mat(ChainKind::Render, 0)).color;
            let male = MaleGene::from_mat(&d.mat(ChainKind::Male, 0));
            let (a, b) = (render, male.tint);
            let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * male.tint_w).round().clamp(0.0, 255.0) as u8;
            let body = [l(a.r, b.r), l(a.g, b.g), l(a.b, b.b)];
            mix_px(DARK, body, v)
        }
        None => mix_px(DARK, [GONE[0], GONE[1], GONE[2]], v),
    }
}

/// The value view of one texel: the sum of the shares, dark to bright green.
fn value_px(list: &[&Sample], hi: Lod, t: IVec2) -> [u8; 4] {
    let v: f32 = list.iter().map(|s| share(s.rect, hi, t)).sum::<f32>().clamp(0.0, 1.0);
    [(16.0 + 30.0 * v) as u8, (24.0 + 200.0 * v) as u8, (24.0 + 60.0 * v) as u8, 255]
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
/// Its DNA and any fetus go with it. dt is in age-seconds, so the page's age speed speeds dying up too.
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

/// The random DNA delete timer. Each time it fires it despawns the DNA of one random living creature that still has it;
/// the health check then sets that creature's Health to 0.
fn timer_system(
    mut commands: Commands,
    mut timer: ResMut<DnaTimer>,
    dnas: Query<(), With<Dna>>,
    owners: Query<(Entity, &DnaRef), Without<Dead>>,
) {
    if !timer.on {
        return;
    }
    timer.left = timer.left.saturating_sub(1);
    if timer.left > 0 {
        return;
    }
    timer.left = timer.every_ticks.max(1);
    let have: Vec<(Entity, Entity)> = owners.iter().filter(|(_, r)| dnas.contains(r.0)).map(|(e, r)| (e, r.0)).collect();
    if have.is_empty() {
        return;
    }
    let k = timer.rng.range_u32(0, have.len() as u32) as usize;
    let (creature, id) = have[k];
    commands.entity(id).despawn();
    timer.deletes += 1;
    timer.pending.push(format!("timer: creature {creature} lost its DNA {id}"));
}

/// One log line per failed spray, take or birth, with the DNA id that does not exist.
fn failures_system(mut missing: MessageReader<DnaMissing>, mut out: ResMut<Failures>) {
    for f in missing.read() {
        let id = f.dna.map(|d| d.to_string()).unwrap_or("none".into());
        let line = format!("failed {}: creature {}, DNA {id} does not exist", format!("{:?}", f.step).to_lowercase(), f.creature);
        if line != out.last {
            out.last = line.clone();
            out.lines.push(line);
        }
    }
}

/// After the health check: despawns every creature that died (its DNA goes with it) and counts the deaths from missing DNA.
fn after_health_system(
    mut commands: Commands,
    mut died: MessageReader<Died>,
    m: Res<StatsMetrics>,
    mut tally: ResMut<Tally>,
) {
    tally.no_dna += m.no_dna as u64;
    for d in died.read() {
        commands.entity(d.entity).try_despawn();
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
    let (w_m, h_m) = {
        let ws = *world.resource::<WorldSize>();
        (ws.w as f32 / 10.0, ws.h as f32 / 10.0)
    };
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
        let pos = Vec2::new(rng.range_f32(0.5, w_m - 0.5), rng.range_f32(0.5, h_m - 0.5));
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
