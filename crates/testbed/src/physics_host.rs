//! Physics tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin), presets, the density and
//! push-out maps, the bodies, click-to-move, live config and metrics. Like the Maps tab, the viewport is the
//! whole map, so all 4 levels are filled over every cell each tick; the page shows the picked one.

use std::collections::VecDeque;

use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_time::TimePlugin;
use ln_core::{texel_centre, CorePlugin, IVec2, Layer, Lod, Render, SimTick, Transform2, Vec2, TEXELS_PER_METRE};
use maps::{collision_of, footprint, CollisionLayer, CollisionMask, DensityMap, MapsPlugin, PushOutMap, WorldSize};
use physics::scenario::{spawn_pile, spawn_random, spawn_rock_wall};
use physics::{Dynamic, MoveIntent, PhysicsConfig, PhysicsMetrics, PhysicsPlugin, RigidBody};
use serde_json::{json, Value};

use crate::lod_host::whole_map;
use crate::{despawn_all, log};

const ROLLING: usize = 30;
const DARK: [u8; 4] = [16, 24, 24, 255];
/// A push arrow every this many cells.
const ARROW_EVERY: usize = 8;

fn mean(q: &VecDeque<f64>) -> Option<f64> {
    if q.is_empty() { None } else { Some(q.iter().sum::<f64>() / q.len() as f64) }
}

/// The App, with all 4 levels over the whole map.
fn build_app(seed: u64) -> App {
    let (settings, viewport) = whole_map();
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, lod: settings, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .insert_resource(viewport);
    // Startup allocates the LOD textures: run it now, so reads before the first frame see the textures.
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

pub struct PhysicsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
    /// The level the maps are shown at, 0..=3.
    level: u32,
    /// Density, push-out and motion ms of the last ROLLING ticks.
    rolling: [VecDeque<f64>; 3],
    nan_logged: bool,
    /// Moving-density bytes per level at the last tick (a change means a reallocation).
    last_bytes: [usize; 4],
    /// Tick of the last "raster jobs" log line (logged at most every 30 ticks).
    last_raster_log: u64,
}

impl PhysicsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut host = PhysicsHost {
            app: build_app(seed),
            resumed: true,
            n,
            seed,
            level: 3,
            rolling: Default::default(),
            nan_logged: false,
            last_bytes: [0; 4],
            last_raster_log: 0,
        };
        host.respawn(n, seed);
        host
    }

    pub fn set_level(&mut self, level: u32) {
        self.level = level.min(3);
    }

    /// Minimum speed for facing and the largest turn per second (rad, 0 off).
    pub fn set_turn(&mut self, min_turn_speed: f32, max_turn_rad_s: f32) {
        let mut cfg = self.app.world_mut().resource_mut::<PhysicsConfig>();
        cfg.min_turn_speed = min_turn_speed.max(0.0);
        cfg.max_turn_rad_s = max_turn_rad_s.max(0.0);
    }

    /// The Random preset with this many bodies and this seed.
    pub fn respawn(&mut self, n: u32, seed: u64) {
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        spawn_random(world, WorldSize::V0, n, seed);
        log::push("info", format!("physics: random, {n} bodies, seed {seed}"));
    }

    /// "random", "pileup" (20 bodies on one texel) or "wall" (rocks and walkers).
    pub fn preset(&mut self, name: &str) {
        match name {
            "pileup" => {
                let world = self.app.world_mut();
                despawn_all(world);
                spawn_pile(world, texel_centre(IVec2::new(128, 80)), 20);
            }
            "wall" => {
                let (world, seed) = (self.app.world_mut(), self.seed);
                despawn_all(world);
                spawn_rock_wall(world, seed);
            }
            _ => {
                let (n, seed) = (self.n, self.seed);
                self.respawn(n, seed);
                return;
            }
        }
        log::push("info", format!("physics: preset {name}"));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_config(&mut self, push: f32, max_push: f32, move_gain: f32, arrive: f32, jitter: f32, bank: f32, stabilise: f32, settle: f32, edge_share: f32) {
        let mut cfg = self.app.world_mut().resource_mut::<PhysicsConfig>();
        *cfg = PhysicsConfig { push, max_push, move_gain, arrive, jitter, bank_density: bank, stabilise, settle, edge_share, ..*cfg };
    }

    pub fn update(&mut self) {
        let before = self.app.world().resource::<SimTick>().0;
        self.app.update();
        self.resumed = false;
        if self.app.world().resource::<SimTick>().0 != before {
            let m = *self.app.world().resource::<PhysicsMetrics>();
            let tick = self.app.world().resource::<SimTick>().0;
            if m.bytes_moving != self.last_bytes {
                if self.last_bytes != [0; 4] {
                    log::push("info", format!("physics: moving density reallocated, bytes per level {:?}", m.bytes_moving));
                }
                self.last_bytes = m.bytes_moving;
            }
            if m.raster_jobs > 0 && tick >= self.last_raster_log + 30 {
                self.last_raster_log = tick;
                log::push("info", format!("physics: {} raster jobs this tick (static density, per chunk)", m.raster_jobs));
            }
            for (q, v) in self.rolling.iter_mut().zip([m.density_ms, m.push_ms, m.motion_ms]) {
                if q.len() == ROLLING {
                    q.pop_front();
                }
                q.push_back(v);
            }
        }
        if self.app.world().resource::<PhysicsMetrics>().nan_fixes > 0 && !self.nan_logged {
            self.nan_logged = true;
            log::push("warn", "physics: a non-finite position or velocity was replaced by its last good value");
        }
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Every moving body of the chosen collision layer gets a MoveIntent to (x, y) metres.
    pub fn click(&mut self, x: f32, y: f32, speed: f32, layer: CollisionLayer) {
        let world = self.app.world_mut();
        let ids: Vec<Entity> = world
            .query_filtered::<(Entity, &Transform2), With<Dynamic>>()
            .iter(world)
            .filter(|(_, t)| collision_of(t.layer.group()) == layer)
            .map(|(e, _)| e)
            .collect();
        for e in ids {
            world.entity_mut(e).insert(MoveIntent { target: Vec2::new(x, y), speed });
        }
    }

    pub fn clear_intents(&mut self) {
        let world = self.app.world_mut();
        let ids: Vec<Entity> = world.query_filtered::<Entity, With<MoveIntent>>().iter(world).collect();
        for e in ids {
            world.entity_mut(e).remove::<MoveIntent>();
        }
    }

    /// Config and metrics for the status line and the panel.
    pub fn metrics(&self) -> Value {
        let w = self.app.world();
        let m = w.resource::<PhysicsMetrics>();
        let c = w.resource::<PhysicsConfig>();
        let f = |o: Option<f64>| o.map_or(Value::Null, |v| json!(v));
        json!({
            "density_ms": f(mean(&self.rolling[0])),
            "push_ms": f(mean(&self.rolling[1])),
            "motion_ms": f(mean(&self.rolling[2])),
            "bodies": m.bodies,
            "oversize": m.oversize,
            "max_density": m.max_density,
            "max_speed": m.max_speed,
            "nan_fixes": m.nan_fixes,
            "level": self.level,
            "bodies_per_level": m.bodies_per_level,
            "raster_jobs": m.raster_jobs,
            "bytes_moving": m.bytes_moving,
            "config": {
                "push": c.push, "max_push": c.max_push, "move_gain": c.move_gain,
                "arrive": c.arrive, "jitter": c.jitter, "bank_density": c.bank_density,
                "min_turn_speed": c.min_turn_speed, "max_turn_rad_s": c.max_turn_rad_s,
            },
        })
    }

    /// Every moving body on the layer (0 Ground, 1 Crowd), flattened as x, y (cells), rot, size (cells).
    pub fn bodies(&mut self, opt: u32) -> Vec<f32> {
        let cl = layer_of(opt);
        let world = self.app.world_mut();
        let mut q = world.query_filtered::<&Transform2, With<Dynamic>>();
        q.iter(world)
            .filter(|t| collision_of(t.layer.group()) == cl)
            .flat_map(|t| [t.pos.x * TEXELS_PER_METRE, t.pos.y * TEXELS_PER_METRE, t.rot, t.size])
            .collect()
    }

    /// RGBA bytes, 256 x 160 cells, row-major: one map at the picked level. Every cell shows the texel that holds it, so
    /// lower levels look blockier. view: density (black to white) | push (black, red, yellow, white).
    /// opt: 0 Ground, 1 Crowd. dmax: the value that is white.
    pub fn view(&self, view: &str, opt: u32, dmax: f32) -> Vec<u8> {
        let cl = layer_of(opt) as usize;
        let dmax = dmax.max(1e-3);
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let dens = &w.resource::<DensityMap>().layers[cl];
        let push = &w.resource::<PushOutMap>().layers[cl];
        let lod = Lod::ALL[self.level as usize];
        let heat = view == "push";
        let mut out = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let t = lod.texel_of(IVec2::new(x, y));
                let v = if heat { push.texel_ref(lod, t)[2] } else { *dens.texel_ref(lod, t) };
                let k = (v / dmax).clamp(0.0, 1.0);
                let px = if heat {
                    [3.0 * k, 3.0 * k - 1.0, 3.0 * k - 2.0].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8)
                } else {
                    [(k * 255.0) as u8; 3]
                };
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        out
    }

    /// The push at the picked level every ARROW_EVERY cells, flattened as x, y (cells), dx, dy, magnitude.
    pub fn arrows(&self, opt: u32) -> Vec<f32> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let g = &w.resource::<PushOutMap>().layers[layer_of(opt) as usize];
        let lod = Lod::ALL[self.level as usize];
        let mut out = Vec::new();
        for y in (ARROW_EVERY / 2..ws.h as usize).step_by(ARROW_EVERY) {
            for x in (ARROW_EVERY / 2..ws.w as usize).step_by(ARROW_EVERY) {
                let p = *g.texel_ref(lod, lod.texel_of(IVec2::new(x as i32, y as i32)));
                out.extend_from_slice(&[x as f32, y as f32, p[0], p[1], p[2]]);
            }
        }
        out
    }
}

/// The page's layer option: 0 Ground, 1 Crowd.
pub fn layer_of(opt: u32) -> CollisionLayer {
    if opt == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd }
}

/// RGBA bytes, 256 x 160 cells, row-major: the bodies and rocks that add density to the layer (0 Ground, 1 Crowd).
pub fn entities_view(app: &mut App, opt: u32) -> Vec<u8> {
    let cl = layer_of(opt);
    entities_picture(app, |_, rb| rb.is_some_and(|rb| rb.layers.layers().any(|l| l == cl)))
}

/// RGBA bytes, 256 x 160 cells, row-major: every entity `keep` accepts, its footprint filled with its colour, layers
/// bottom to top. High rocks (both collision layers) get an orange outline.
pub fn entities_picture(app: &mut App, keep: impl Fn(&Transform2, Option<&RigidBody>) -> bool) -> Vec<u8> {
    let ws = *app.world().resource::<WorldSize>();
    let mut pic = vec![DARK; (ws.w * ws.h) as usize];
    let world = app.world_mut();
    let mut q = world.query::<(&Transform2, &Render, Option<&RigidBody>)>();
    for layer in Layer::ALL {
        for (t, r, rb) in q.iter(world) {
            if t.layer != layer || !keep(t, rb) {
                continue;
            }
            let c = r.color();
            let fp = footprint(t.pos, t.size, ws);
            let high = rb.is_some_and(|rb| rb.layers == CollisionMask::BOTH);
            for (x, y) in fp.cells() {
                let edge = high && (x == fp.x0 || x == fp.x1 - 1 || y == fp.y0 || y == fp.y1 - 1);
                pic[(y as u32 * ws.w + x as u32) as usize] = if edge { [255, 138, 61, 255] } else { [c.r, c.g, c.b, 255] };
            }
        }
    }
    pic.into_iter().flatten().collect()
}
