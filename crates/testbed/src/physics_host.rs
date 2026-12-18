//! Physics tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin), presets, the body,
//! density and push-out pictures, click-to-move, live config and metrics.

use std::collections::VecDeque;

use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_time::TimePlugin;
use ln_core::{texel_centre, CorePlugin, IVec2, Render, SimTick, Transform2, Vec2};
use maps::{collision_of, footprint, CollisionLayer, CollisionMask, DensityMap, MapsPlugin, PushOutMap, WorldSize};
use physics::scenario::{spawn_pile, spawn_random, spawn_rock_wall};
use physics::{Dynamic, MoveIntent, PhysicsConfig, PhysicsMetrics, PhysicsPlugin, RigidBody};
use serde_json::{json, Value};

use crate::{despawn_all, log};

const ROLLING: usize = 30;
const DARK: [u8; 4] = [16, 24, 24, 255];
/// A direction arrow every this many texels.
const ARROW_EVERY: usize = 8;

fn mean(q: &VecDeque<f64>) -> Option<f64> {
    if q.is_empty() { None } else { Some(q.iter().sum::<f64>() / q.len() as f64) }
}

pub struct PhysicsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
    /// Density, push-out and motion ms of the last ROLLING ticks.
    rolling: [VecDeque<f64>; 3],
    nan_logged: bool,
}

impl PhysicsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
            .add_plugins(PhysicsPlugin::default());
        let mut host = PhysicsHost {
            app,
            resumed: true,
            n,
            seed,
            rolling: Default::default(),
            nan_logged: false,
        };
        host.respawn(n, seed);
        host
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
        *cfg = PhysicsConfig { push, max_push, move_gain, arrive, jitter, bank_density: bank, stabilise, settle, edge_share };
    }

    pub fn update(&mut self) {
        let before = self.app.world().resource::<SimTick>().0;
        self.app.update();
        self.resumed = false;
        if self.app.world().resource::<SimTick>().0 != before {
            let m = *self.app.world().resource::<PhysicsMetrics>();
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
            "config": {
                "push": c.push, "max_push": c.max_push, "move_gain": c.move_gain,
                "arrive": c.arrive, "jitter": c.jitter, "bank_density": c.bank_density,
            },
        })
    }

    /// Bodies and rocks: each footprint filled with the body's colour.
    fn draw_bodies(&mut self) -> Vec<[u8; 4]> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic = vec![DARK; (ws.w * ws.h) as usize];
        let world = self.app.world_mut();
        let mut q = world.query::<(&Transform2, &Render, Option<&RigidBody>)>();
        for (t, r, rb) in q.iter(world) {
            let c = r.color();
            let px = [c.r, c.g, c.b, 255];
            let fp = footprint(t.pos, t.size, ws);
            for y in fp.y0..fp.y1 {
                let row = (y as u32 * ws.w) as usize;
                pic[row + fp.x0 as usize..row + fp.x1 as usize].fill(px);
            }
            // High rocks (both layers) get an orange outline.
            if rb.is_some_and(|rb| rb.layers == CollisionMask::BOTH) {
                let edge = [255, 138, 61, 255];
                for y in fp.y0..fp.y1 {
                    for x in fp.x0..fp.x1 {
                        if x == fp.x0 || x == fp.x1 - 1 || y == fp.y0 || y == fp.y1 - 1 {
                            pic[(y as u32 * ws.w + x as u32) as usize] = edge;
                        }
                    }
                }
            }
        }
        pic
    }

    /// RGBA bytes, 256 x 160 texels, row-major. view: bodies | density | push. opt: 0 Ground, 1 Crowd.
    /// dmax: the density (or push-out magnitude) that is white (or full heat).
    pub fn view(&mut self, view: &str, opt: u32, dmax: f32) -> Vec<u8> {
        let cl = if opt == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
        let dmax = dmax.max(1e-3);
        let ws = *self.app.world().resource::<WorldSize>();
        let pic = if view == "bodies" { self.draw_bodies() } else { Vec::new() };
        let w = self.app.world();
        let dens = w.resource::<DensityMap>();
        let push = w.resource::<PushOutMap>();
        let mut out = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h {
            for x in 0..ws.w {
                let i = (y * ws.w + x) as usize;
                let px = match view {
                    "density" => {
                        let k = (*dens.layers[cl as usize].texel_ref(ln_core::Lod::L3, ln_core::IVec2::new(x as i32, y as i32)) / dmax).clamp(0.0, 1.0);
                        let g = (k * 255.0) as u8;
                        [g, g, g, 255]
                    }
                    "push" => {
                        // Black to red, yellow, white.
                        let k = (push.layers[cl as usize].texel_ref(ln_core::Lod::L3, ln_core::IVec2::new(x as i32, y as i32))[2] / dmax).clamp(0.0, 1.0);
                        [
                            ((3.0 * k).clamp(0.0, 1.0) * 255.0) as u8,
                            ((3.0 * k - 1.0).clamp(0.0, 1.0) * 255.0) as u8,
                            ((3.0 * k - 2.0).clamp(0.0, 1.0) * 255.0) as u8,
                            255,
                        ]
                    }
                    _ => pic[i],
                };
                out.extend_from_slice(&px);
            }
        }
        out
    }

    /// Push-out samples every ARROW_EVERY texels, flattened as x, y, dx, dy, magnitude (texel units).
    pub fn arrows(&self, opt: u32) -> Vec<f32> {
        let cl = if opt == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
        let ws = *self.app.world().resource::<WorldSize>();
        let push = self.app.world().resource::<PushOutMap>();
        let g = &push.layers[cl as usize];
        let mut out = Vec::new();
        for y in (ARROW_EVERY / 2..ws.h as usize).step_by(ARROW_EVERY) {
            for x in (ARROW_EVERY / 2..ws.w as usize).step_by(ARROW_EVERY) {
                let p = *g.texel_ref(ln_core::Lod::L3, ln_core::IVec2::new(x as i32, y as i32));
                out.extend_from_slice(&[x as f32, y as f32, p[0], p[1], p[2]]);
            }
        }
        out
    }
}
