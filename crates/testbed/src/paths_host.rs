//! Paths tab: its own App (CorePlugin, MapsPlugin, PhysicsPlugin, PathfindingPlugin) and the bridge that
//! turns each path's current node into a MoveIntent. Rocks are two statics (Ground and Crowd) so they
//! block both layers; this is host-only until the GDD's rock model lands.

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::TimePlugin;
use lod::LodState;
use ln_core::{in_slice, CorePlugin, IVec2, Layer, Lod, Rgba8, SimRng, SimTick, Transform2, Vec2};
use maps::{collision_of, CollisionLayer, CollisionMask, MapsPlugin, WorldSize};
use pathfinding::{NavConfig, NavGrid, Path, PathMetrics, PathRequest, PathSet, PathStatus, PathfindingPlugin};
use physics::scenario::{spawn_body, spawn_rock};
use physics::{Dynamic, MoveIntent, PhysicsPlugin};
use serde_json::{json, Value};

use crate::lod_host::whole_map;
use crate::physics_host::layer_of;
use crate::{despawn_all, log};

const ROLLING: usize = 30;

/// Speed used for the MoveIntents the bridge writes. Set by the last click.
#[derive(Resource)]
struct BridgeSpeed(f32);

/// Wander mode: every body, on its own staggered clock, asks for a route to a random point near itself.
#[derive(Resource, Clone, Copy)]
pub struct Wander {
    pub on: bool,
    /// Farthest a new goal may be from the body, m.
    pub range: f32,
    /// Ticks between one body's new goals. Bodies are staggered (in_slice), so requests are spread evenly.
    pub every: u32,
}

fn wander_system(
    w: Res<Wander>,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    mut rng: Local<SimRng>,
    mut commands: Commands,
    q: Query<(Entity, &Transform2), With<Dynamic>>,
) {
    if !w.on {
        return;
    }
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for (e, t) in &q {
        if !in_slice(e.index().index(), w.every.max(1), tick.0) {
            continue;
        }
        let angle = rng.range_f32(0.0, std::f32::consts::TAU);
        let dist = rng.range_f32(0.0, w.range);
        let goal = (t.pos + Vec2::from_angle(angle) * dist).clamp(Vec2::splat(0.05), Vec2::new(wm - 0.05, hm - 0.05));
        commands.entity(e).insert(PathRequest { goal, layer: collision_of(t.layer.group()) });
    }
}

/// Each path's current node becomes the body's MoveIntent. Queued: the goal. Arrived or Failed: no intent.
fn bridge_system(mut commands: Commands, speed: Res<BridgeSpeed>, q: Query<(Entity, &Path), With<PathRequest>>) {
    for (e, p) in &q {
        match p.status {
            PathStatus::Queued => {
                commands.entity(e).insert(MoveIntent { target: p.goal, speed: speed.0 });
            }
            PathStatus::Ready => {
                if let Some(c) = p.current() {
                    commands.entity(e).insert(MoveIntent { target: c, speed: speed.0 });
                }
            }
            PathStatus::Arrived | PathStatus::Failed => {
                commands.entity(e).remove::<MoveIntent>();
            }
        }
    }
}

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
        .add_plugins(PathfindingPlugin)
        .insert_resource(BridgeSpeed(1.0))
        .insert_resource(Wander { on: true, range: 3.0, every: 120 })
        .insert_resource(viewport)
        .add_systems(FixedUpdate, (wander_system.before(PathSet::Queue), bridge_system.after(PathSet::Follow)));
    // Startup allocates the LOD textures: run it now, so reads before the first frame see the textures.
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

pub struct PathsHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
    /// The route grid shown, 0..=3.
    level: u32,
    /// Size in cells of the walkers spawned by respawn; None for the random sizes 1 to 4.
    body_size: Option<f32>,
    rolling: [VecDeque<f64>; 2],
}

/// N bodies (random colour, Ground or Crowd, size 1 to 4 cells unless `body_size` is set, density 0.5 to 2),
/// 8 random rocks (size 10 to 30, alternately small (GROUND) and high (BOTH)) and one wall of high rocks across
/// the middle with a gap between y = 6 m and y = 10 m.
fn spawn_world(world: &mut World, n: u32, seed: u64, body_size: Option<f32>) {
    let mut rng = SimRng::from_seed(seed);
    let (wm, hm) = (25.6f32, 16.0f32);
    for _ in 0..n {
        let colour = Rgba8::rgb(rng.range_u32(40, 256) as u8, rng.range_u32(40, 256) as u8, rng.range_u32(40, 256) as u8);
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let random_size = rng.range_f32(1.0, 4.0);
        let size = body_size.unwrap_or(random_size);
        let density = rng.range_f32(0.5, 2.0);
        let pos = Vec2::new(rng.range_f32(0.5, wm - 0.5), rng.range_f32(0.5, hm - 0.5));
        spawn_body(world, pos, size, layer, density, 1.0, 2.0, Vec2::ZERO, colour);
    }
    for i in 0..8 {
        let size = rng.range_f32(10.0, 30.0);
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let layers = if i % 2 == 0 { CollisionMask::GROUND } else { CollisionMask::BOTH };
        spawn_rock(world, pos, size, layers);
    }
    for y in [1.0, 3.0, 5.0, 11.0, 13.0, 15.0] {
        spawn_rock(world, Vec2::new(12.8, y), 20.0, CollisionMask::BOTH);
    }
}

impl PathsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut host = PathsHost { app: build_app(seed), resumed: true, n, seed, level: 3, body_size: None, rolling: Default::default() };
        host.respawn(n, seed);
        host
    }

    pub fn set_level(&mut self, level: u32) {
        self.level = level.min(3);
    }

    /// Walkers spawned from now on (by respawn) get this size in cells; 0 or less restores the random sizes.
    pub fn set_body_size(&mut self, cells: f32) {
        self.body_size = if cells > 0.0 { Some(cells) } else { None };
    }

    /// Own count and seed: the Paths tab does not follow the top bar's N.
    pub fn respawn(&mut self, n: u32, seed: u64) {
        self.n = n;
        self.seed = seed;
        let body_size = self.body_size;
        let world = self.app.world_mut();
        despawn_all(world);
        spawn_world(world, n, seed, body_size);
        log::push("info", format!("paths: {n} bodies, seed {seed}"));
    }

    pub fn update(&mut self) {
        let before = self.app.world().resource::<SimTick>().0;
        self.app.update();
        self.resumed = false;
        if self.app.world().resource::<SimTick>().0 != before {
            let m = self.app.world().resource::<PathMetrics>().clone();
            for (q, v) in self.rolling.iter_mut().zip([m.nav_ms, m.solve_ms]) {
                if q.len() == ROLLING {
                    q.pop_front();
                }
                q.push_back(v);
            }
        }
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Wander mode on or off, the goal range (m), the seconds between one body's goals, and the speed.
    pub fn set_wander(&mut self, on: bool, range: f32, every_s: f32, speed: f32) {
        let every = ln_core::secs_to_ticks(every_s);
        self.app.world_mut().insert_resource(Wander { on, range: range.max(0.1), every });
        self.app.world_mut().insert_resource(BridgeSpeed(speed));
    }

    /// Every moving body of the chosen layer gets a PathRequest to (x, y) metres.
    pub fn click(&mut self, x: f32, y: f32, speed: f32, layer: CollisionLayer) {
        self.app.world_mut().insert_resource(BridgeSpeed(speed));
        let world = self.app.world_mut();
        let ids: Vec<Entity> = world
            .query_filtered::<(Entity, &Transform2), With<Dynamic>>()
            .iter(world)
            .filter(|(_, t)| collision_of(t.layer.group()) == layer)
            .map(|(e, _)| e)
            .collect();
        for e in ids {
            world.entity_mut(e).insert(PathRequest { goal: Vec2::new(x, y), layer });
        }
    }

    /// Right click: every body drops its request, path and intent.
    pub fn clear(&mut self) {
        let world = self.app.world_mut();
        let ids: Vec<Entity> = world.query_filtered::<Entity, With<PathRequest>>().iter(world).collect();
        for e in ids {
            world.entity_mut(e).remove::<(PathRequest, Path, MoveIntent)>();
        }
    }

    /// Shift click places a high rock (BOTH), Alt click a small one (GROUND), at (x, y) metres.
    /// Replanning follows from the nav grid refresh.
    pub fn place_rock(&mut self, x: f32, y: f32, high: bool) {
        let layers = if high { CollisionMask::BOTH } else { CollisionMask::GROUND };
        spawn_rock(self.app.world_mut(), Vec2::new(x, y), 20.0, layers);
    }

    pub fn set_config(&mut self, block_density: f32, budget: u32, fast_path_cost: f32) {
        let mut cfg = self.app.world_mut().resource_mut::<NavConfig>();
        cfg.block_density = block_density;
        cfg.budget = budget;
        cfg.fast_path_cost = fast_path_cost;
    }

    pub fn metrics(&self) -> Value {
        let w = self.app.world();
        let m = w.resource::<PathMetrics>();
        let c = w.resource::<NavConfig>();
        let f = |o: Option<f64>| o.map_or(Value::Null, |v| json!(v));
        json!({
            "nav_ms": f(mean(&self.rolling[0])),
            "solve_ms": f(mean(&self.rolling[1])),
            "queued": m.queued,
            "solved_this_tick": m.solved_this_tick,
            "fast_paths": m.fast_paths,
            "astar": m.astar,
            "failed": m.failed,
            "level": self.level,
            "solves_per_level": m.solves_per_level,
            "refined": m.refined,
            "max_expanded": m.max_expanded,
            "config": { "block_density": c.block_density, "budget": c.budget, "fast_path_cost": c.fast_path_cost },
        })
    }

    /// RGBA bytes, 256 x 160 cells: the picked level's route grid for a layer (opt 0 Ground, 1 Crowd). Every cell shows
    /// the node that holds it, so lower levels look blockier: a wall is dark red, the rest is darker the more it costs.
    pub fn view(&self, opt: u32) -> Vec<u8> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let st = w.resource::<LodState>();
        let lod = Lod::ALL[self.level as usize];
        let layer = &w.resource::<NavGrid>().layers[layer_of(opt) as usize][self.level as usize];
        let mut out = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let node = lod.texel_of(IVec2::new(x, y));
                let px = if layer.blocked(st, node) {
                    [120, 20, 20, 255]
                } else {
                    let g = (255.0 / (1.0 + layer.cost_at(node))) as u8;
                    [g, g, g, 255]
                };
                out.extend_from_slice(&px);
            }
        }
        out
    }

    /// Bodies of the chosen layer with their path: [{x, y, status, goal, nodes, cursor}] (metres).
    pub fn paths(&mut self, opt: u32) -> Value {
        let cl = if opt == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
        let world = self.app.world_mut();
        let mut q = world.query::<(&Transform2, Option<&Path>, Option<&PathRequest>)>();
        let mut out = Vec::new();
        for (t, path, req) in q.iter(world) {
            let Some(req) = req else { continue };
            if req.layer != cl {
                continue;
            }
            let status = match path.map(|p| p.status) {
                None => "none",
                Some(PathStatus::Queued) => "queued",
                Some(PathStatus::Ready) => "ready",
                Some(PathStatus::Arrived) => "arrived",
                Some(PathStatus::Failed) => "failed",
            };
            let nodes: Vec<[f32; 2]> = path
                .map(|p| p.nodes.iter().map(|n| [n.x, n.y]).collect())
                .unwrap_or_default();
            out.push(json!({
                "x": t.pos.x, "y": t.pos.y, "status": status,
                "goal": [req.goal.x, req.goal.y],
                "nodes": nodes,
                "cursor": path.map_or(0, |p| p.cursor),
                "lod": path.map_or(3, |p| p.lod.0),
            }));
        }
        Value::Array(out)
    }
}
