//! Grass tab: its own App (TimePlugin, CorePlugin, MapsPlugin, GrassPlugin), rocks and grass only, no creatures.
//! The grass cadences are fixed when the plugin is built, so a settings change rebuilds the app (speed and pause are
//! carried over). Views: the colour map (LowerGrass, HigherGrass, seen Lower, seen Higher) and the plants in their
//! own colour under their TexelCover mask.

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_platform::time::Instant;
use bevy_time::TimePlugin;
use ln_core::{CorePlugin, Layer, LayerGroup, Render, SimControl, SimRng, SimSpeed, Transform2};
use maps::{cover_hit, footprint, ColorMap, MapStatic, MapsPlugin, MapsSet, TexelCover, WorldSize};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sim::grass::{grass_bundle, grass_extras, Grass, GrassKind, GrassMetrics, GrassPlugin};
use sim::scenario::{Scatter, World as ScenarioWorld};
use sim::tuning::{GrassObj, RockObj};
use sim::world_gen::scatter;

use crate::{log, swatch};

const DARK: [u8; 4] = [16, 24, 24, 255];
const ROLLING: usize = 30;
/// Salt for the testbed's world, so it differs from the sim's own world generation.
const GRASS_SALT: u64 = 0x6A_55;

/// Everything the Grass tab can change. The page sends it as JSON, the defaults come from `grass_defaults`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GrassConfig {
    pub seed: u64,
    /// Share of the world covered by rocks, and by each grass kind at the start.
    pub rock_spread: f32,
    pub algae_spread: f32,
    pub weed_spread: f32,
    /// Cadences in ticks (30 ticks = 1 sim second).
    pub age_every: u32,
    pub seed_every: u32,
    pub wave_every: u32,
    pub algae: GrassObj,
    pub weed: GrassObj,
}

impl Default for GrassConfig {
    fn default() -> Self {
        Self {
            seed: 1,
            rock_spread: 0.04,
            algae_spread: 0.15,
            weed_spread: 0.10,
            age_every: 150,
            seed_every: 300,
            wave_every: 8,
            algae: GrassObj::algae(),
            weed: GrassObj::weed(),
        }
    }
}

impl GrassConfig {
    /// Range checks for the whole config. The message names the field.
    fn check(&self) -> Result<(), String> {
        for (name, v) in [("rock_spread", self.rock_spread), ("algae_spread", self.algae_spread), ("weed_spread", self.weed_spread)] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name}: must be between 0 and 1 (got {v})"));
            }
        }
        for (name, v) in [("age_every", self.age_every), ("seed_every", self.seed_every), ("wave_every", self.wave_every)] {
            if v == 0 {
                return Err(format!("{name}: must be at least 1 tick"));
            }
        }
        self.algae.validate("algae").map_err(|e| e.0)?;
        self.weed.validate("weed").map_err(|e| e.0)?;
        Ok(())
    }
}

/// Wall-clock stamps around the static colour bake (index 0), rolling over ROLLING runs.
#[derive(Resource, Default)]
struct Stamps {
    start: Option<Instant>,
    recent: VecDeque<f64>,
}

impl Stamps {
    fn mean(&self) -> Option<f64> {
        if self.recent.is_empty() {
            None
        } else {
            Some(self.recent.iter().sum::<f64>() / self.recent.len() as f64)
        }
    }
}

fn begin_bake(mut s: ResMut<Stamps>) {
    s.start = Some(Instant::now());
}

fn end_bake(mut s: ResMut<Stamps>) {
    if let Some(t) = s.start.take() {
        if s.recent.len() == ROLLING {
            s.recent.pop_front();
        }
        s.recent.push_back(t.elapsed().as_secs_f64() * 1000.0);
    }
}

/// Plants and rocks from the config. Sizes come from the sim's default scatter, clamped to each kind's size range.
fn spawn_world(world: &mut World, cfg: &GrassConfig) {
    let ws = *world.resource::<WorldSize>();
    let mut rng = SimRng::from_seed(cfg.seed ^ GRASS_SALT);
    let defaults = ScenarioWorld::default();
    let rock = RockObj::default();
    for (pos, size) in scatter(ws.w, ws.h, &Scatter { spread: cfg.rock_spread, size: defaults.rocks.size }, &mut rng) {
        world.spawn((Transform2 { pos, size, layer: Layer::Ground }, Render::new(rock.colour), MapStatic));
    }
    let kinds = [
        (GrassKind::Algae, cfg.algae_spread, defaults.algae.size, &cfg.algae),
        (GrassKind::Weed, cfg.weed_spread, defaults.weed.size, &cfg.weed),
    ];
    for (kind, spread, sizes, o) in kinds {
        for (pos, size) in scatter(ws.w, ws.h, &Scatter { spread, size: sizes }, &mut rng) {
            let side = size.clamp(o.size.0, o.size.1);
            let age = rng.range_f32(0.0, o.max_age_s * 0.5);
            let seed = rng.next_u32();
            let mut e = world.spawn(grass_bundle(kind, o, pos, side, age, seed));
            grass_extras(o, side).insert_world(&mut e);
        }
    }
}

fn build(cfg: &GrassConfig) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: cfg.seed })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0 })
        .add_plugins(GrassPlugin {
            kinds: [cfg.algae.clone(), cfg.weed.clone()],
            every: (cfg.age_every, cfg.seed_every, cfg.wave_every),
        })
        .init_resource::<Stamps>()
        .add_systems(FixedUpdate, (begin_bake.before(MapsSet::Bake), end_bake.after(MapsSet::Bake)));
    spawn_world(app.world_mut(), cfg);
    app
}

pub struct GrassHost {
    pub app: App,
    pub cfg: GrassConfig,
    pub resumed: bool,
    updates: u64,
    last: GrassMetrics,
}

impl GrassHost {
    pub fn new(seed: u64) -> Self {
        let cfg = GrassConfig { seed, ..GrassConfig::default() };
        let app = build(&cfg);
        Self { app, cfg, resumed: true, updates: 0, last: GrassMetrics::default() }
    }

    /// Rebuilds the app with a new config. Speed and pause carry over.
    pub fn reset(&mut self, cfg: GrassConfig) -> Result<(), String> {
        cfg.check()?;
        let speed: SimSpeed = *self.app.world().resource::<SimSpeed>();
        let paused = self.app.world().resource::<SimControl>().paused;
        let mut app = build(&cfg);
        *app.world_mut().resource_mut::<SimSpeed>() = speed;
        app.world_mut().resource_mut::<SimControl>().paused = paused;
        self.app = app;
        self.cfg = cfg;
        self.resumed = true;
        self.updates = 0;
        self.last = GrassMetrics::default();
        log::push("info", format!("grass: rebuilt, seed {}", self.cfg.seed));
        Ok(())
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
        self.updates += 1;
        // Sampled: once a second of sim time, log what changed.
        if self.updates % 30 == 0 {
            let m = self.app.world().resource::<GrassMetrics>().clone();
            let (died, blocked, seeded) = (m.died_old - self.last.died_old, m.seed_blocked - self.last.seed_blocked, m.seeded - self.last.seeded);
            if died + blocked + seeded > 0 {
                log::push("info", format!("grass: +{seeded} seeded, +{blocked} blocked, +{died} old-age deaths"));
            }
            self.last = m;
        }
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Counts, cover, seeding, deaths, waves and bake ms, under "grass".
    pub fn metrics(&self) -> Value {
        let w = self.app.world();
        let m = w.resource::<GrassMetrics>();
        let s = w.resource::<Stamps>();
        json!({
            "grass": {
                "count": { "algae": m.count[0], "weed": m.count[1] },
                "cover": { "algae": m.cover[0], "weed": m.cover[1] },
                "seeded": m.seeded,
                "seed_blocked": m.seed_blocked,
                "died_old": m.died_old,
                "eaten": m.eaten,
                "waves": m.waves,
                "bake_ms": s.mean(),
            }
        })
    }

    /// RGBA bytes, 256 x 160 texels. view: 0 LowerGrass colour, 1 HigherGrass colour, 2 seen Lower, 3 seen Higher,
    /// 4 plants in their own colour under their mask.
    pub fn view(&mut self, view: u32) -> Vec<u8> {
        let ws = *self.app.world().resource::<WorldSize>();
        if view == 4 {
            return self.plants(ws);
        }
        let cm = self.app.world().resource::<ColorMap>();
        let mut out = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h {
            for x in 0..ws.w {
                let m = match view {
                    0 => cm.layer(Layer::LowerGrass).mask.get(x, y),
                    1 => cm.layer(Layer::HigherGrass).mask.get(x, y),
                    2 => cm.seen_mask(LayerGroup::Lower, x, y),
                    _ => cm.seen_mask(LayerGroup::Higher, x, y),
                };
                let px = if m.is_empty() {
                    DARK
                } else {
                    let (mut sum, n) = ([0u32; 3], m.count());
                    for b in m.iter() {
                        let (r, g, bl) = swatch(b);
                        sum[0] += r as u32;
                        sum[1] += g as u32;
                        sum[2] += bl as u32;
                    }
                    [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255]
                };
                out.extend_from_slice(&px);
            }
        }
        out
    }

    /// Each plant's footprint in its own colour where its TexelCover paints; lower layer first, then higher.
    fn plants(&mut self, ws: WorldSize) -> Vec<u8> {
        let mut pic = vec![DARK; (ws.w * ws.h) as usize];
        let world = self.app.world_mut();
        let mut q = world.query::<(&Grass, &Transform2, &Render, &TexelCover)>();
        for layer in [Layer::LowerGrass, Layer::HigherGrass] {
            for (_, t, r, c) in q.iter(world) {
                if t.layer != layer {
                    continue;
                }
                let col = r.color();
                let fp = footprint(t.pos, t.size, ws);
                for y in fp.y0..fp.y1 {
                    for x in fp.x0..fp.x1 {
                        if cover_hit(*c, x as u32, y as u32) {
                            pic[(y as u32 * ws.w + x as u32) as usize] = [col.r, col.g, col.b, 255];
                        }
                    }
                }
            }
        }
        pic.into_iter().flatten().collect()
    }
}

/// Config defaults as JSON, for the page's form.
pub fn defaults_json() -> String {
    serde_json::to_string(&GrassConfig::default()).unwrap_or_else(|_| "{}".into())
}

/// Parses a config from the page. The error text names the field.
pub fn parse_config(text: &str) -> Result<GrassConfig, String> {
    serde_json::from_str::<GrassConfig>(text).map_err(|e| e.to_string())
}
