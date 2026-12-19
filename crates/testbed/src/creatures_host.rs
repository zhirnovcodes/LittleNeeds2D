//! Creatures tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, PathfindingPlugin, StatsPlugin,
//! ActionsPlugin). One creature and one target on an empty map of 192 x 192 cells. There is no needs, AI or DNA plugin:
//! the creature does only what run() orders, and the target stands still. Creatures are built with dna::build_creature
//! (mother DNA for females, father for males). Host-only stand-ins play the sim's part: a corpse where a creature dies,
//! a poop where a SpawnRequest of kind Poop says, a ring where a male sprays its DNA. The LOD of the page is drawing
//! only: sprite_pixels returns tinted texels for the page to draw.

use std::collections::VecDeque;
use std::time::Duration;

use actions::chain::{ActionChain, Order, Target};
use actions::ids::{template, ATTACK, EAT, FLEE, REST, SOCIALIZE};
use actions::{ActionRates, ActionSet, ActionsConfig, ActionsPlugin, Gait, SpawnKind, SpawnRequest, Sub};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::CommandQueue;
use bevy_time::TimePlugin;
use creatures::{at_lod, load_types, multiply, own_actions, species_of, CreatureType};
use dna::build::{build_creature, build_poop, decode};
use dna::chain::Dna;
use lod::{LodSettings, Viewport};
use ln_core::{texel_centre, ActionId, CorePlugin, IVec2, Layer, Lod, Render, Rgba8, SimRng, SimTick, Transform2, Vec2, TICK_HZ};
use maps::{footprint, Edible, MapsPlugin, WorldSize};
use physics::PhysicsPlugin;
use serde_json::{json, Value};
use stats::{Bio, DeathCause, Died, Dead, DnaRef, Sex, Stats, StatsPlugin, StatsSet};

use crate::{despawn_all, hex_of, log};

/// The map: 192 x 192 cells of 0.1 m. The target fits inside it at every angle, also at SLIDER_MAX.
const WORLD: WorldSize = WorldSize { w: 192, h: 192 };
const CELL_M: f32 = 0.1;
const CENTRE: Vec2 = Vec2::new(9.6, 9.6);
/// Edge-to-edge gap in metres: the slider's range. The default is clamped to MIN_DIST..=MAX_DIST.
pub const MIN_DIST: f32 = 0.05;
pub const MAX_DIST: f32 = 2.0;
pub const SLIDER_MAX: f32 = 6.0;
/// Sim seconds a ring stays on the page.
const RING_S: f32 = 1.0;
const ALGAE: Rgba8 = Rgba8::rgb(40, 125, 45);
const ALGAE_SIZE: f32 = 6.0;
const ALGAE_NUTRITION: f32 = 200.0;
const CORPSE_NUTRITION: f32 = 40.0;
/// The five creatures, in display order (the Creatures tab's list).
const TYPE_NAMES: [&str; 5] = ["minnow", "carp", "pike", "snail", "crayfish"];
/// The target choices: the five creatures, then food and a point.
pub const TARGETS: [&str; 9] = ["minnow", "carp", "pike", "snail", "crayfish", "algae", "corpse", "poop", "point"];
/// The action names by id (0 to 8), as the Actions tab has them.
const NAMES: [&str; 9] = ["wander", "idle", "eat", "attack", "flee", "rest", "socialize", "toilet", "sleep"];

/// Start stats: every stat 50, Health full.
fn start_stats() -> Stats {
    let mut s = Stats([50.0; 7]);
    s.set(stats::StatKind::Health, 100.0);
    s
}

fn name_of(a: ActionId) -> &'static str {
    NAMES.get(a.0 as usize).copied().unwrap_or("?")
}

/// Whether an action aims at a target (the others get no target in their order).
fn has_target(a: ActionId) -> bool {
    [EAT, ATTACK, FLEE, REST, SOCIALIZE].contains(&a)
}

/// Table 4.3: the default target of an action for a creature. None: the action uses no target.
pub fn default_target(creature: &str, action: ActionId) -> Option<&'static str> {
    match action {
        EAT => Some(if creature == "pike" { "corpse" } else { "algae" }),
        ATTACK => Some(if creature == "crayfish" { "snail" } else { "minnow" }),
        FLEE => Some(if creature == "snail" { "crayfish" } else { "pike" }),
        SOCIALIZE => TYPE_NAMES.iter().copied().find(|n| *n == creature),
        REST => Some("point"),
        _ => None,
    }
}

/// Section 4.4: distance = clamp(0.7 × speed × time limit, 0.05 m, 2 m), in metres edge to edge.
pub fn distance_m(speed: f32, limit: f32) -> f32 {
    (0.7 * speed * limit).clamp(MIN_DIST, MAX_DIST)
}

/// Speed (m/s) and time limit (s) of the first step of an action, from ActionsConfig::default(). A walking step (PathTo,
/// or MoveTo with Walk) is walk_frac × max_speed; Run is max_speed. None when the first step does not move.
fn first_step(action: ActionId, max_speed: f32, walk_frac: f32, cfg: &ActionsConfig) -> Option<(f32, f32)> {
    match template(action, cfg).first() {
        Some(Sub::PathTo { .. }) => Some((walk_frac * max_speed, cfg.step_time.path_to)),
        Some(Sub::MoveTo { gait, .. }) => {
            let speed = match gait {
                Gait::Walk => walk_frac * max_speed,
                Gait::Run => max_speed,
            };
            Some((speed, cfg.step_time.move_to))
        }
        _ => None,
    }
}

/// The centre of the cell of a body (its centre and size) nearest to `from`. Creatures aim at the nearest cell of the colour
/// they see (needs), never at a body's centre, so the tab's orders do the same.
fn nearest_cell(from: Vec2, pos: Vec2, size: f32) -> Vec2 {
    let fp = footprint(pos, size, WORLD);
    let x = ((from.x / CELL_M).floor() as i32).clamp(fp.x0, fp.x1 - 1);
    let y = ((from.y / CELL_M).floor() as i32).clamp(fp.y0, fp.y1 - 1);
    texel_centre(IVec2::new(x, y))
}

/// The default distance of an action for a creature with these speeds. Actions whose first step does not move: 2 m.
pub fn default_distance(action: ActionId, max_speed: f32, walk_frac: f32) -> f32 {
    match first_step(action, max_speed, walk_frac, &ActionsConfig::default()) {
        Some((speed, limit)) => distance_m(speed, limit),
        None => MAX_DIST,
    }
}

/// A creature type with its DNA, from its species files.
struct Kind {
    name: &'static str,
    title: String,
    description: String,
    sprites: u16,
    mother: Dna,
    father: Dna,
}

/// Which creature a body is, alive or dead: its corpse is drawn with the same sprite. Page only; the sim does not read it.
#[derive(Component, Clone, Copy)]
struct Looks(&'static str);

/// The colour of a corpse: the creature's own, half as bright (as the sim's).
fn corpse_render(c: Rgba8) -> Render {
    Render::new(Rgba8::new(c.r / 2, c.g / 2, c.b / 2, c.a)).with_order(ln_core::draw_order::CORPSE)
}

/// The order waiting for the creature's chain (set by run, applied by order_system after Attach).
#[derive(Resource, Default)]
struct PendingOrder(Option<(Entity, Order)>);

/// Sprays of DNA (SpawnKind::Dna) in the last RING_S seconds: where, and the tick they were sent.
#[derive(Resource, Default)]
struct Rings(VecDeque<(Vec2, u64)>);

/// Puts the order on the creature's chain once Attach has given it one, so the chain runs it this tick.
fn order_system(mut pending: ResMut<PendingOrder>, mut q: Query<&mut ActionChain>) {
    let Some((e, order)) = pending.0 else { return };
    if let Ok(mut chain) = q.get_mut(e) {
        chain.force(order);
        pending.0 = None;
    }
}

/// After the stats: a dead creature leaves a corpse (food) where it fell, facing the same way, and is removed.
fn death_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut died: MessageReader<Died>,
    bodies: Query<(&Transform2, &Render, &Looks)>,
) {
    for d in died.read() {
        let kind = match d.cause {
            DeathCause::Health => "health",
            DeathCause::Starved => "starved",
        };
        log::push("warn", format!("tick {}: kill: {kind} at ({:.2}, {:.2}) m", tick.0, d.pos.x, d.pos.y));
        if let Ok((t, r, looks)) = bodies.get(d.entity) {
            commands.spawn((
                Transform2 { pos: d.pos, size: t.size, layer: Layer::Ground, rot: t.rot },
                corpse_render(r.color()),
                *looks,
                Edible { nutrition: CORPSE_NUTRITION },
            ));
        }
        commands.entity(d.entity).despawn();
    }
}

/// After the actions: a Poop request leaves the parent's poop (build_poop from its DNA); a Dna request draws a ring.
fn spawn_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut requests: MessageReader<SpawnRequest>,
    mut rings: ResMut<Rings>,
    parents: Query<&DnaRef>,
    dnas: Query<&Dna>,
) {
    for s in requests.read() {
        match s.kind {
            SpawnKind::Poop => {
                let dna = parents.get(s.parent).ok().and_then(|r| dnas.get(r.0).ok());
                if let Some(dna) = dna {
                    commands.spawn(build_poop(dna, s.pos));
                    log::push("info", format!("tick {}: poop at ({:.2}, {:.2}) m", tick.0, s.pos.x, s.pos.y));
                }
            }
            SpawnKind::Dna => rings.0.push_back((s.pos, tick.0)),
        }
    }
}

/// Where and when the page draws the scene: the Creatures host.
pub struct CreaturesHost {
    pub app: App,
    pub resumed: bool,
    kinds: Vec<Kind>,
    /// Index into kinds; the sex picks the parent file (mother for female, father for male).
    kind: usize,
    sex: Sex,
    action: ActionId,
    /// One of TARGETS.
    target: &'static str,
    /// The distance the user chose; None: the default of the action (4.4).
    distance: Option<f32>,
    /// The distance of the last reset (default or chosen), metres.
    used_distance: f32,
    /// The LOD level of the page's creature (drawing only).
    lod: Lod,
    /// Where the target stands around the creature, and which way it faces (radians). Rolled anew by each run.
    angle: f32,
    facing: f32,
    rng: SimRng,
    creature: Option<Entity>,
    /// The target's body, when it is a creature, food or poop; None for a point.
    body: Option<Entity>,
    /// Where the order aims: the point of a point target, else the cell of the target's body nearest to the creature.
    target_pos: Vec2,
    target_layer: Layer,
    target_mask: ln_core::ColorMask,
}

fn world_map() -> (LodSettings, Viewport) {
    let settings = LodSettings { enabled: true, zoom_min: 8.0, zoom_max: 8.0, screen_px: bevy_math::UVec2::new(1024, 256), ..LodSettings::default() };
    (settings, Viewport { centre: CENTRE, size_m: Vec2::new(19.2, 19.2), zoom: 8.0 })
}

/// Builds a bundle in a bare World: the commands are applied at once, and the new entity is returned.
fn spawn_with(world: &mut World, f: impl FnOnce(&mut Commands) -> Entity) -> Entity {
    let mut queue = CommandQueue::default();
    let e = {
        let mut cmd = Commands::new(&mut queue, world);
        f(&mut cmd)
    };
    queue.apply(world);
    e
}

fn other(sex: Sex) -> Sex {
    if sex == Sex::Female { Sex::Male } else { Sex::Female }
}

impl CreaturesHost {
    pub fn new(seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WORLD, comfort_every: 15, comfort_offset: 0, lod: world_map().0, ..MapsPlugin::default() })
            .insert_resource(world_map().1)
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(pathfinding::PathfindingPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(ActionsPlugin)
            .init_resource::<PendingOrder>()
            .init_resource::<Rings>()
            .add_systems(FixedUpdate, order_system.after(ActionSet::Attach).before(ActionSet::Run))
            .add_systems(FixedUpdate, death_system.after(StatsSet::Health))
            .add_systems(FixedUpdate, spawn_system.after(ActionSet::Apply));
        // Startup allocates the LOD textures before the first reset reads them.
        app.world_mut().run_schedule(bevy_app::Startup);
        let kinds = load_types()
            .expect("creatures.ron loads")
            .into_iter()
            .map(|t: CreatureType| {
                let name = TYPE_NAMES.iter().copied().find(|n| *n == t.name).expect("a listed type");
                let (mother, father) = species_of(&t.name).expect("known type").expect("species files load");
                Kind { name, title: t.title, description: t.description, sprites: t.sprites, mother, father }
            })
            .collect();
        let mut host = CreaturesHost {
            app,
            resumed: true,
            kinds,
            kind: 0,
            sex: Sex::Female,
            action: EAT,
            target: "algae",
            distance: None,
            used_distance: MAX_DIST,
            lod: Lod(3),
            angle: 0.0,
            facing: 0.0,
            rng: SimRng::from_seed(seed),
            creature: None,
            body: None,
            target_pos: Vec2::ZERO,
            target_layer: Layer::Ground,
            target_mask: ln_core::ColorMask::EMPTY,
        };
        host.roll();
        host.reset(false);
        host
    }

    /// A new random direction and facing for the target.
    fn roll(&mut self) {
        self.angle = self.rng.range_f32(0.0, std::f32::consts::TAU);
        self.facing = self.rng.range_f32(0.0, std::f32::consts::TAU);
    }

    /// Removes everything in the scene and puts the creature at the centre of the map, facing right, and the target at the
    /// rolled angle around it, edge to edge at the distance. Full Health and 50 for every other stat. With order, the action
    /// is ordered towards the target (ActionChain::force, applied in the next tick).
    fn reset(&mut self, order: bool) {
        let kind = &self.kinds[self.kind];
        let (kind_name, mother, father) = (kind.name, kind.mother.clone(), kind.father.clone());
        let (sex, action, target_name, chosen) = (self.sex, self.action, self.target, self.distance);
        let kind_index = self.kind;
        let target_kinds: Vec<(&'static str, Dna, Dna)> =
            self.kinds.iter().map(|k| (k.name, k.mother.clone(), k.father.clone())).collect();
        let world = self.app.world_mut();
        despawn_all(world);
        world.resource_mut::<PendingOrder>().0 = None;
        world.resource_mut::<Rings>().0.clear();

        // The creature, aged to half its lifespan.
        let own_dna = if sex == Sex::Female { mother.clone() } else { father.clone() };
        let age = decode(&own_dna).aging.lifespan * 0.5;
        let c = spawn_with(world, |cmd| build_creature(cmd, own_dna.clone(), sex, Vec2::ZERO, age));
        let (size_c, colour_c, max_speed, walk_frac) = {
            let t = *world.get::<Transform2>(c).expect("creature transform");
            let r = *world.get::<Render>(c).expect("creature render");
            let max_speed = world.get::<Bio>(c).expect("creature bio").max_speed;
            let walk_frac = world.get::<ActionRates>(c).expect("creature rates").walk_frac;
            (t.size, r.color(), max_speed, walk_frac)
        };
        world.entity_mut(c).insert((start_stats(), Looks(kind_name)));
        let distance = chosen.unwrap_or_else(|| default_distance(action, max_speed, walk_frac));
        self.used_distance = distance;

        // The target: a creature of the chosen type (the other sex for Socialize with its own type, else female), food, or a point.
        let mut body = None;
        let mut target_layer = Layer::Ground;
        let mut target_mask = ln_core::ColorMask::EMPTY;
        let mut target_size = 0.0;
        match target_name {
            "algae" => {
                let e = spawn_with(world, |cmd| {
                    cmd.spawn((
                        Transform2 { pos: Vec2::ZERO, size: ALGAE_SIZE, layer: Layer::Ground, rot: 0.0 },
                        Render::new(ALGAE),
                        Edible { nutrition: ALGAE_NUTRITION },
                    ))
                    .id()
                });
                target_size = ALGAE_SIZE;
                body = Some(e);
            }
            "corpse" => {
                let e = spawn_with(world, |cmd| {
                    cmd.spawn((
                        Transform2 { pos: Vec2::ZERO, size: size_c, layer: Layer::Ground, rot: 0.0 },
                        corpse_render(colour_c),
                        Looks(kind_name),
                        Edible { nutrition: CORPSE_NUTRITION },
                    ))
                    .id()
                });
                target_size = size_c;
                body = Some(e);
            }
            "poop" => {
                let poop = build_poop(&own_dna, Vec2::ZERO);
                let e = spawn_with(world, |cmd| cmd.spawn(poop).id());
                target_size = world.get::<Transform2>(e).expect("poop transform").size;
                body = Some(e);
            }
            "point" => {}
            name => {
                let idx = TYPE_NAMES.iter().position(|n| *n == name).unwrap_or(0);
                let tsex = if idx == kind_index && action == SOCIALIZE { other(sex) } else { Sex::Female };
                let (tname, tm, tf) = &target_kinds[idx];
                let tdna = if tsex == Sex::Female { tm.clone() } else { tf.clone() };
                let tage = decode(&tdna).aging.lifespan * 0.5;
                let e = spawn_with(world, |cmd| build_creature(cmd, tdna.clone(), tsex, Vec2::ZERO, tage));
                world.entity_mut(e).insert((start_stats(), Looks(tname)));
                target_size = world.get::<Transform2>(e).expect("target transform").size;
                target_layer = world.get::<Transform2>(e).expect("target transform").layer;
                target_mask = world.get::<Render>(e).expect("target render").mask();
                body = Some(e);
            }
        }
        // A point has no size: its radius is 0.
        let radius_t = target_size * CELL_M / 2.0;

        // Edge to edge, in the rolled direction.
        let radius_c = size_c * CELL_M / 2.0;
        let pos_c = CENTRE;
        let pos_t = CENTRE + Vec2::from_angle(self.angle) * (radius_c + distance + radius_t);
        let facing = self.facing;
        if let Some(mut t) = world.get_mut::<Transform2>(c) {
            t.pos = pos_c;
            t.rot = 0.0;
        }
        if let Some(e) = body {
            if let Some(mut t) = world.get_mut::<Transform2>(e) {
                t.pos = pos_t;
                t.rot = facing;
            }
        }
        self.target_pos = if target_size > 0.0 { nearest_cell(pos_c, pos_t, target_size) } else { pos_t };
        self.target_layer = target_layer;
        self.target_mask = target_mask;
        self.creature = Some(c);
        self.body = body;

        if order {
            let target = has_target(action).then_some(Target { pos: self.target_pos, layer: target_layer, mask: target_mask });
            world.resource_mut::<PendingOrder>().0 = Some((c, Order { action, target }));
        }
        log::push("info", format!("creatures: {} {} reset, distance {:.2} m, target {}", kind_name, if sex == Sex::Female { "female" } else { "male" }, distance, target_name));
    }

    /// The tick: one app.update() of the Creatures app.
    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Run action: the scene is rebuilt, with the target at a new random angle, and the action ordered towards it.
    pub fn run(&mut self) {
        self.roll();
        self.reset(true);
        log::push("info", format!("creatures: run {} towards {}", name_of(self.action), self.target));
    }

    /// Creature and sex. Resets the scene. Another creature also gets the action's default target and distance, which
    /// depend on it. Returns the target and the distance now used.
    pub fn set_creature(&mut self, name: &str, sex: &str) -> Value {
        self.sex = if sex == "male" { Sex::Male } else { Sex::Female };
        match self.kinds.iter().position(|k| k.name == name) {
            Some(i) if i != self.kind => {
                self.kind = i;
                return self.set_action(self.action.0 as u32);
            }
            _ => self.reset(false),
        }
        json!({ "target": self.target, "distance": self.used_distance })
    }

    /// Action. Sets its default target (4.3) when it has one; the default distance applies again. Resets the scene.
    /// Returns the target and the distance now used.
    pub fn set_action(&mut self, action: u32) -> Value {
        self.action = ActionId(action as u16);
        self.distance = None;
        if let Some(t) = default_target(self.kinds[self.kind].name, self.action) {
            self.target = t;
        }
        self.reset(false);
        json!({ "target": self.target, "distance": self.used_distance })
    }

    /// Target by name (one of TARGETS). Resets the scene.
    pub fn set_target(&mut self, name: &str) {
        if let Some(t) = TARGETS.iter().copied().find(|t| *t == name) {
            self.target = t;
            self.reset(false);
        }
    }

    /// The distance the user chose (metres, edge to edge; 0.05 to 6). Resets the scene.
    pub fn set_distance(&mut self, metres: f32) {
        self.distance = Some(metres.clamp(MIN_DIST, SLIDER_MAX));
        self.reset(false);
    }

    /// The LOD of the page's sprites (drawing only). Does not reset.
    pub fn set_lod(&mut self, level: u32) {
        self.lod = Lod(level.min(3) as u8);
    }

    /// The five types: name, title, description, sprite variants, and the actions each uses (ids).
    pub fn types_json(&self) -> Value {
        Value::Array(
            self.kinds
                .iter()
                .map(|k| {
                    let actions: Vec<u16> = own_actions(&k.mother).iter().map(|a| a.0).collect();
                    json!({ "name": k.name, "title": k.title, "description": k.description, "sprites": k.sprites, "actions": actions })
                })
                .collect(),
        )
    }

    /// Stats: the scene, the creature's chain, its stats and the result line. Metres and sim seconds.
    pub fn scene(&mut self) -> Value {
        let tick = self.app.world().resource::<SimTick>().0;
        // What the run left behind: the corpse of a kill, and poop.
        let body = self.body;
        let world = self.app.world_mut();
        let mut q = world.query_filtered::<(Entity, &Transform2, &Render, Option<&Looks>), With<Edible>>();
        let extras: Vec<Value> = q
            .iter(world)
            .filter(|(e, ..)| Some(*e) != body)
            .map(|(_, t, r, l)| json!({ "looks": l.map(|l| l.0), "x": t.pos.x, "y": t.pos.y, "size": t.size, "rot": t.rot, "colour": hex_of(r.color().r, r.color().g, r.color().b) }))
            .collect();
        let w = self.app.world();
        let mut out = json!({
            "extras": extras,
            "target_at": [self.target_pos.x, self.target_pos.y],
            "sim_s": tick as f64 / TICK_HZ,
            "distance": self.used_distance,
            "kind": self.kinds[self.kind].name,
            "action": name_of(self.action),
            "action_id": self.action.0,
            "target": self.target,
            "sex": if self.sex == Sex::Female { "female" } else { "male" },
            "creature": Value::Null,
            "target_body": Value::Null,
            "point": if self.body.is_none() { json!([self.target_pos.x, self.target_pos.y]) } else { Value::Null },
            "rings": [],
            "lod": self.lod.0,
        });
        let mut result = "not run yet".to_string();
        if let Some(c) = self.creature {
            if let (Some(t), Some(r)) = (w.get::<Transform2>(c), w.get::<Render>(c)) {
                let chain = w.get::<ActionChain>(c);
                let stats = w.get::<Stats>(c).map(|s| s.0.to_vec()).unwrap_or_default();
                let (step, in_step, now) = match chain.and_then(|ch| ch.current.as_ref()) {
                    Some(run) => {
                        let steps: Vec<String> = run.steps.iter().map(sub_name).collect();
                        let step = steps.get(run.cursor as usize).cloned().unwrap_or_default();
                        result = format!("running {}, step {} ({}), {:.1} s", name_of(run.order.action), run.cursor, step, run.in_step);
                        (step, run.in_step, Some(run.order.action))
                    }
                    None => (String::new(), 0.0, None),
                };
                if now.is_none() {
                    if let Some((a, o)) = chain.and_then(|ch| ch.last) {
                        result = format!("{} {}", name_of(a), outcome_label(o));
                    }
                }
                out["creature"] = json!({
                    "x": t.pos.x, "y": t.pos.y, "size": t.size, "rot": t.rot,
                    "layer": format!("{:?}", t.layer),
                    "colour": hex_of(r.color().r, r.color().g, r.color().b),
                    "gene": 0,
                    "stats": stats,
                    "step": step, "in_step": in_step,
                    "running": now.map(|a| name_of(a)).unwrap_or(""),
                    "dead": w.get::<Dead>(c).is_some(),
                });
            }
        }
        if let Some(b) = self.body {
            if let (Some(t), Some(r)) = (w.get::<Transform2>(b), w.get::<Render>(b)) {
                out["target_body"] = json!({
                    "looks": w.get::<Looks>(b).map(|l| l.0),
                    "x": t.pos.x, "y": t.pos.y, "size": t.size, "rot": t.rot,
                    "layer": format!("{:?}", t.layer),
                    "colour": hex_of(r.color().r, r.color().g, r.color().b),
                    "gene": 0,
                });
            }
        }
        let rings: Vec<Value> = w
            .resource::<Rings>()
            .0
            .iter()
            .filter_map(|(p, t)| {
                let age = (tick.saturating_sub(*t)) as f32 / TICK_HZ as f32;
                (age < RING_S).then(|| json!([p.x, p.y, age]))
            })
            .collect();
        out["rings"] = Value::Array(rings);
        out["result"] = json!(result);
        out
    }

    /// RGBA bytes of a creature's sprite at a LOD level, tinted with rgb (multiply). The page draws them as a square
    /// of the side in the length (side = sqrt(len / 4)); empty for an unknown name.
    pub fn sprite_pixels(name: &str, lod: u32, rgb: (u8, u8, u8)) -> Vec<u8> {
        let lod = Lod(lod.min(3) as u8);
        match at_lod(name, 0, lod) {
            Some(s) => multiply(&s, Rgba8::rgb(rgb.0, rgb.1, rgb.2)).px.iter().flatten().copied().collect(),
            None => Vec::new(),
        }
    }
}

/// The name of a sub-action: its variant's name from its Debug text.
fn sub_name(s: &Sub) -> String {
    let d = format!("{s:?}");
    d.split(|c: char| c == ' ' || c == '{' || c == '(').next().unwrap_or("?").to_string()
}

fn outcome_label(o: actions::Outcome) -> String {
    match o {
        actions::Outcome::Success => "success".into(),
        actions::Outcome::Canceled => "canceled".into(),
        actions::Outcome::Fail(c) => format!(
            "fail: {}",
            match c {
                actions::FailCode::Gone => "target gone",
                actions::FailCode::NoPath => "no path",
                actions::FailCode::Timeout => "time ran out",
                actions::FailCode::Unreachable => "unreachable",
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actions::ids::{IDLE, SLEEP, TOILET};
    use bevy_time::TimeUpdateStrategy;

    /// One tick of the sim at 30 Hz (33.3 ms), so one update is one tick.
    const TICK_NS: u64 = 33_333_334;

    fn host() -> CreaturesHost {
        let mut h = CreaturesHost::new(1);
        h.app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
        // The first update after startup has no time step; this one primes the clock so each later update is one tick.
        h.update();
        h
    }

    /// Every body of the scene (an entity with a Transform2).
    fn bodies(h: &mut CreaturesHost) -> Vec<Entity> {
        let w = h.app.world_mut();
        let mut q = w.query_filtered::<Entity, With<Transform2>>();
        q.iter(w).collect()
    }

    /// K6: run resets the scene. Both are moved, their stats changed, a corpse added: after run the start positions and
    /// stats are exact and only the two bodies exist. 0 frames.
    #[test]
    fn k6_run_resets_the_scene() {
        let mut h = host();
        h.set_target("minnow");
        h.set_action(ATTACK.0 as u32);
        let (c, b) = (h.creature.unwrap(), h.body.unwrap());
        {
            let w = h.app.world_mut();
            w.get_mut::<Transform2>(c).unwrap().pos = Vec2::new(1.0, 1.0);
            w.get_mut::<Transform2>(b).unwrap().pos = Vec2::new(2.0, 2.0);
            w.get_mut::<Stats>(c).unwrap().set(stats::StatKind::Satiety, 3.0);
            w.spawn((Transform2::new(Vec2::new(5.0, 5.0), 3.0, Layer::Ground), Edible { nutrition: 9.0 }));
        }
        h.run();
        let w = h.app.world();
        let tc = w.get::<Transform2>(h.creature.unwrap()).unwrap();
        let tb = w.get::<Transform2>(h.body.unwrap()).unwrap();
        assert_eq!((tc.pos, tc.rot), (CENTRE, 0.0), "the creature is at the centre, facing right");
        let away = (tc.size + tb.size) * CELL_M / 2.0 + h.used_distance;
        assert!(tb.pos.distance(CENTRE + Vec2::from_angle(h.angle) * away) < 1e-4, "the target is at the rolled angle, edge to edge at the distance");
        assert_eq!(tb.rot, h.facing);
        let s = *w.get::<Stats>(h.creature.unwrap()).unwrap();
        assert_eq!(s.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 50.0], "Health full, the rest 50");
        let sb = *w.get::<Stats>(h.body.unwrap()).unwrap();
        assert_eq!(sb.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 50.0], "the target too");
        assert_eq!(bodies(&mut h).len(), 2, "only the two bodies exist");
    }

    /// K7: run orders the action at the target. After run and one tick, the chain runs the chosen action with the target's
    /// nearest cell, layer and mask. 1 frame.
    #[test]
    fn k7_run_orders_the_action_at_the_target() {
        let mut h = host();
        h.set_target("minnow");
        h.set_action(ATTACK.0 as u32);
        h.run();
        let (c, b) = (h.creature.unwrap(), h.body.unwrap());
        let (pos, layer, mask) = {
            let w = h.app.world();
            let t = w.get::<Transform2>(b).unwrap();
            (nearest_cell(w.get::<Transform2>(c).unwrap().pos, t.pos, t.size), t.layer, w.get::<Render>(b).unwrap().mask())
        };
        h.update();
        let w = h.app.world();
        let chain = w.get::<ActionChain>(c).unwrap();
        let run = chain.current.as_ref().expect("the order started in this tick");
        assert_eq!(run.order.action, ATTACK);
        assert_eq!(run.order.target, Some(Target { pos, layer, mask }));
        assert!(!mask.is_empty(), "a creature target carries its colour mask");
    }

    /// K10: what a run leaves behind is in the scene the page draws, and the target itself is listed once. 0 frames.
    #[test]
    fn k10_the_scene_lists_what_a_run_leaves_behind() {
        let mut h = host();
        h.set_action(EAT.0 as u32);
        assert_eq!(h.scene()["extras"].as_array().map(Vec::len), Some(0), "the algae target is not an extra");
        h.app.world_mut().spawn((Transform2::new(Vec2::new(5.0, 6.0), 3.0, Layer::Ground), Render::new(Rgba8::rgb(100, 50, 20)), Edible { nutrition: 9.0 }));
        let s = h.scene();
        assert_eq!(s["extras"].as_array().map(Vec::len), Some(1));
        assert_eq!((s["extras"][0]["x"].as_f64(), s["extras"][0]["y"].as_f64()), (Some(5.0), Some(6.0)));
    }

    /// K14: a corpse looks like the creature it was: same sprite, size and direction, half as bright, on the lower layer.
    /// 1 frame.
    #[test]
    fn k14_a_corpse_looks_like_the_creature_it_was() {
        let mut h = host();
        h.set_target("minnow");
        let b = h.body.unwrap();
        let (size, rot, colour) = {
            let mut e = h.app.world_mut().entity_mut(b);
            e.get_mut::<Stats>().unwrap().set(stats::StatKind::Health, 0.0);
            let (t, r) = (e.get::<Transform2>().unwrap(), e.get::<Render>().unwrap());
            (t.size, t.rot, r.color())
        };
        h.update();
        let w = h.app.world_mut();
        let mut q = w.query_filtered::<(&Transform2, &Render), (With<Looks>, With<Edible>)>();
        let (t, r) = q.single(w).expect("one corpse");
        assert_eq!((t.size, t.rot, t.layer), (size, rot, Layer::Ground));
        let c = r.color();
        assert_eq!((c.r, c.g, c.b), (colour.r / 2, colour.g / 2, colour.b / 2));
        let s = h.scene();
        let drawn: Vec<_> = s["extras"].as_array().unwrap().iter().filter(|x| x["looks"] == "minnow").collect();
        assert_eq!(drawn.len(), 1, "the page gets the minnow's sprite for the corpse");
    }

    /// K13: each run rolls a new angle, and a change of the distance keeps it. The largest bodies at the largest distance
    /// stay on the map in every direction. Fixed seed, 0 frames.
    #[test]
    fn k13_each_run_puts_the_target_at_a_new_angle() {
        let mut h = host();
        h.run();
        let first = h.angle;
        h.run();
        assert_ne!(h.angle, first);
        let second = h.angle;
        h.set_creature("pike", "female");
        h.set_target("pike");
        h.set_distance(SLIDER_MAX);
        assert_eq!(h.angle, second, "only run rolls");
        for k in 0..8 {
            h.angle = k as f32 * std::f32::consts::FRAC_PI_4;
            h.reset(false);
            let t = *h.app.world().get::<Transform2>(h.body.unwrap()).unwrap();
            let (r, w) = (t.size * CELL_M / 2.0, WORLD.w as f32 * CELL_M);
            assert!(t.pos.min_element() - r >= 0.0 && t.pos.max_element() + r <= w, "angle {k}: {:?} is on the map", t.pos);
        }
    }

    /// K12: an order aims at the cell of the body nearest to the creature. Pure. A 6-cell body centred at x 11.25 m: from the
    /// left the aim is its first column, from inside the body it is the creature's own cell.
    #[test]
    fn k12_an_order_aims_at_the_nearest_cell() {
        let body = Vec2::new(11.25, 6.45);
        let fp = footprint(body, 6.0, WORLD);
        assert_eq!(fp.x1 - fp.x0, 6);
        assert_eq!(nearest_cell(Vec2::new(8.65, 6.45), body, 6.0), texel_centre(IVec2::new(fp.x0, 64)));
        assert_eq!(nearest_cell(Vec2::new(11.25, 6.45), body, 6.0), texel_centre(IVec2::new(112, 64)));
    }

    /// K11: another creature gets its own default target; another sex keeps the chosen one. 0 frames.
    #[test]
    fn k11_another_creature_gets_its_default_target() {
        let mut h = host();
        h.set_action(EAT.0 as u32);
        assert_eq!(h.set_creature("pike", "female")["target"], "corpse");
        h.set_target("poop");
        assert_eq!(h.set_creature("pike", "male")["target"], "poop");
    }

    /// K8: default target (every row of table 4.3) and the distance formula of 4.4 at a middle value and at both limits.
    /// Pure.
    #[test]
    fn k8_default_target_and_distance() {
        assert_eq!(default_target("minnow", EAT), Some("algae"));
        assert_eq!(default_target("pike", EAT), Some("corpse"));
        assert_eq!(default_target("pike", ATTACK), Some("minnow"));
        assert_eq!(default_target("crayfish", ATTACK), Some("snail"));
        assert_eq!(default_target("minnow", FLEE), Some("pike"));
        assert_eq!(default_target("carp", FLEE), Some("pike"));
        assert_eq!(default_target("snail", FLEE), Some("crayfish"));
        assert_eq!(default_target("carp", SOCIALIZE), Some("carp"), "same species, other sex");
        assert_eq!(default_target("minnow", REST), Some("point"));
        for a in [ActionId::WANDER, IDLE, SLEEP, TOILET] {
            assert_eq!(default_target("minnow", a), None, "not used: greyed out");
        }

        // Middle: 0.7 x 0.5 x 5 = 1.75 m, inside the range.
        assert!((distance_m(0.5, 5.0) - 1.75).abs() < 1e-5);
        // Lower limit: 0.7 x 0.01 x 1 = 0.007 m, raised to 0.05 m.
        assert_eq!(distance_m(0.01, 1.0), MIN_DIST);
        // Upper limit: 0.7 x 3 x 5 = 10.5 m, lowered to 2 m.
        assert_eq!(distance_m(3.0, 5.0), MAX_DIST);
        // An action whose first step does not move is 2 m.
        assert_eq!(default_distance(IDLE, 1.0, 0.4), MAX_DIST);
    }
}
