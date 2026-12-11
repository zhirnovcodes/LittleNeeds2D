//! Vision tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, VisionPlugin). Creatures are
//! physics bodies with a NearSightedVision and targets: two chase targets (other creatures' colours) and
//! run-away targets (the colours of the creatures hunting them). A bridge turns each scan into a MoveIntent.
//! The targets and the moves are host-only; the crate only sees VisionTargets.

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::TimePlugin;
use ln_core::{
    texel_centre, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, TickSet, Transform2,
    Vec2, VisionHit, VisionResult,
};
use maps::{footprint, ColorMap, CollisionMask, MapStatic, MapsPlugin, WorldSize};
use physics::scenario::{spawn_body, spawn_rock};
use physics::{MoveIntent, PhysicsPlugin};
use serde_json::{json, Value};
use vision::{in_view, Groups, NearSightedVision, View, VisionConfig, VisionMetrics, VisionPlugin, VisionSet, VisionTarget, VisionTargets};

use crate::{despawn_all, hex_of, log, swatch};

const DARK: [u8; 4] = [16, 24, 24, 255];
/// m/s for chasing and running away.
const FULL_SPEED: f32 = 1.0;
/// m/s while wandering.
const WANDER_SPEED: f32 = 0.4;
/// m: how far ahead of the creature a run-away point is set.
const FLEE_STEP: f32 = 4.0;
/// m: a wander point counts as reached inside this distance.
const ARRIVE: f32 = 0.5;
const MAX_TARGETS: usize = 8;
const CHASE_PER_CREATURE: usize = 2;
const MIN_CREATURES: u32 = 3;
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const WEED: Rgba8 = Rgba8::rgb(40, 200, 40);
const WORLD_W_M: f32 = 25.6;
const WORLD_H_M: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Chase,
    Flee,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Chase => "chase",
            Kind::Flee => "flee",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Wandering,
    Chasing,
    Fleeing,
}

impl State {
    fn code(self) -> &'static str {
        match self {
            State::Wandering => "wander",
            State::Chasing => "chase",
            State::Fleeing => "flee",
        }
    }
}

/// What one target means to the host. Same order as the creature's VisionTargets.
#[derive(Clone, Copy, Debug)]
struct Info {
    kind: Kind,
    colour: Rgba8,
    group: LayerGroup,
}

/// Host-only brain: the target list, the state shown on the page, and a wander point.
#[derive(Component)]
struct Mind {
    base_range: u16,
    infos: Vec<Info>,
    state: State,
    wander: Option<Vec2>,
    rng: SimRng,
    index: u32,
}

/// A 1-texel body the user dropped (shift-click). Plain body: painted, never moved.
#[derive(Component)]
struct Probe;

#[derive(Resource, Default)]
struct Selected(Option<Entity>);

#[derive(Resource)]
struct RangeScale(f32);

fn random_colour(rng: &mut SimRng) -> Rgba8 {
    Rgba8::rgb(
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
    )
}

/// Each creature's scan result becomes its move. Acts only on creatures scanned this tick.
fn bridge_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    selected: Res<Selected>,
    mut q: Query<(Entity, &Transform2, &VisionResult, &mut Mind)>,
) {
    let now = tick.0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let bounds = (Vec2::splat(0.5), Vec2::new(wm - 0.5, hm - 0.5));
    for (e, t, res, mut mind) in &mut q {
        if res.tick != now {
            continue;
        }
        // Nearest seen run-away target, and nearest seen chase target.
        let mut flee: Option<(f32, IVec2)> = None;
        let mut chase: Option<(f32, IVec2)> = None;
        for (i, info) in mind.infos.iter().enumerate() {
            let Some(hit) = res.hits.get(i) else { continue };
            let Some(at) = hit.nearest else { continue };
            let slot = match info.kind {
                Kind::Flee => &mut flee,
                Kind::Chase => &mut chase,
            };
            if slot.is_none_or(|(d, _)| hit.dist < d) {
                *slot = Some((hit.dist, at));
            }
        }

        let (state, target, speed) = if let Some((_, at)) = flee {
            let mut dir = t.pos - texel_centre(at);
            if dir.length_squared() < 1e-6 {
                dir = Vec2::X;
            }
            let goal = (t.pos + dir.normalize() * FLEE_STEP).clamp(bounds.0, bounds.1);
            mind.wander = None;
            (State::Fleeing, goal, FULL_SPEED)
        } else if let Some((_, at)) = chase {
            mind.wander = None;
            (State::Chasing, texel_centre(at), FULL_SPEED)
        } else {
            let goal = match mind.wander {
                Some(w) if w.distance(t.pos) >= ARRIVE => w,
                _ => Vec2::new(mind.rng.range_f32(bounds.0.x, bounds.1.x), mind.rng.range_f32(bounds.0.y, bounds.1.y)),
            };
            mind.wander = Some(goal);
            (State::Wandering, goal, WANDER_SPEED)
        };

        mind.state = state;
        commands.entity(e).insert(MoveIntent { target, speed });

        if selected.0 == Some(e) {
            let hits: Vec<String> = mind
                .infos
                .iter()
                .zip(res.hits.iter())
                .map(|(inf, h)| format!("{} {}", inf.kind.label(), h.count))
                .collect();
            log::push(
                "info",
                format!(
                    "tick {now}: hits [{}] -> {} to ({:.1}, {:.1}) m at {speed} m/s",
                    hits.join(", "),
                    state.code(),
                    target.x,
                    target.y
                ),
            );
        }
    }
}

fn spawn_grass(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x6A55);
    for i in 0..12 {
        let (layer, colour) = if i < 6 { (Layer::LowerGrass, ALGAE) } else { (Layer::HigherGrass, WEED) };
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        let size = rng.range_f32(10.0, 30.0);
        world.spawn((Transform2 { pos, size, layer }, Render::new(colour), MapStatic));
    }
}

fn spawn_rocks(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed ^ 0x0C0C);
    for i in 0..4 {
        let pos = Vec2::new(rng.range_f32(0.0, WORLD_W_M), rng.range_f32(0.0, WORLD_H_M));
        let size = rng.range_f32(10.0, 24.0);
        let layers = if i % 2 == 0 { CollisionMask::GROUND } else { CollisionMask::BOTH };
        spawn_rock(world, pos, size, layers);
    }
}

/// n creatures, then two chase targets each (other creatures' colours), then each hunted creature gets
/// its hunter's colour as a run-away target. Over 8 targets: the extra run-away targets are dropped and logged.
fn spawn_creatures(world: &mut World, n: u32, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    let mut ids = Vec::with_capacity(n as usize);
    let mut meta: Vec<(Rgba8, LayerGroup)> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let colour = random_colour(&mut rng);
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let size = rng.range_f32(1.0, 3.0);
        let pos = Vec2::new(rng.range_f32(0.5, WORLD_W_M - 0.5), rng.range_f32(0.5, WORLD_H_M - 0.5));
        let groups = if rng.next_f32() < 0.2 {
            Groups::Both
        } else if layer.group() == LayerGroup::Lower {
            Groups::Lower
        } else {
            Groups::Higher
        };
        let range = rng.range_u32(8, 41) as u16;
        let e = spawn_body(world, pos, size, layer, 1.0, 1.0, 2.0, Vec2::ZERO, colour);
        world.entity_mut(e).insert((
            NearSightedVision { range, groups },
            Mind {
                base_range: range,
                infos: Vec::new(),
                state: State::Wandering,
                wander: None,
                rng: SimRng::derive(seed, i),
                index: i,
            },
        ));
        ids.push(e);
        meta.push((colour, layer.group()));
    }

    let mut infos: Vec<Vec<Info>> = vec![Vec::new(); n as usize];
    let mut pairs = Vec::new();
    for a in 0..n as usize {
        let mut picked: Vec<usize> = Vec::new();
        while picked.len() < CHASE_PER_CREATURE && n > 1 {
            let b = rng.range_u32(0, n) as usize;
            if b != a && !picked.contains(&b) {
                picked.push(b);
            }
        }
        for b in picked {
            infos[a].push(Info { kind: Kind::Chase, colour: meta[b].0, group: meta[b].1 });
            pairs.push((a, b));
        }
    }
    let mut dropped = 0u32;
    for (a, b) in pairs {
        if infos[b].len() < MAX_TARGETS {
            infos[b].push(Info { kind: Kind::Flee, colour: meta[a].0, group: meta[a].1 });
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        log::push("warn", format!("vision: {dropped} run-away targets dropped (a creature may have at most {MAX_TARGETS})"));
    }

    for (i, e) in ids.into_iter().enumerate() {
        let list = std::mem::take(&mut infos[i]);
        let targets = VisionTargets(
            list.iter()
                .map(|inf| VisionTarget { mask: ColorMask::of(inf.colour), group: inf.group })
                .collect(),
        );
        world.entity_mut(e).insert(targets);
        world.get_mut::<Mind>(e).expect("creature has a Mind").infos = list;
    }
}

/// Texels of the selected creature's circle, if one is selected.
fn selected_view(w: &World) -> Option<View> {
    let e = w.resource::<Selected>().0?;
    let t = w.get::<Transform2>(e)?;
    let v = w.get::<NearSightedVision>(e)?;
    let ws = *w.resource::<WorldSize>();
    Some(View::new(t.pos, v.range, footprint(t.pos, t.size, ws)))
}

/// Average swatch of the buckets set in a mask.
fn mask_colour(m: ColorMask) -> [u8; 4] {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for bucket in m.iter() {
        let (sr, sg, sb) = swatch(bucket);
        r += sr as u32;
        g += sg as u32;
        b += sb as u32;
        n += 1;
    }
    [(r / n) as u8, (g / n) as u8, (b / n) as u8, 255]
}

pub struct VisionHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
}

impl VisionHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0 })
            .add_plugins(PhysicsPlugin::default())
            .add_plugins(VisionPlugin)
            .insert_resource(Selected::default())
            .insert_resource(RangeScale(1.0))
            .add_systems(FixedUpdate, bridge_system.after(VisionSet::Scan).in_set(TickSet::Behaviour));
        let mut host = VisionHost { app, resumed: true, n, seed };
        host.respawn(n, seed);
        host
    }

    /// Called from the top bar's respawn with its N and seed.
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let n = n.max(MIN_CREATURES);
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        *world.resource_mut::<Selected>() = Selected(None);
        spawn_grass(world, seed);
        spawn_rocks(world, seed);
        spawn_creatures(world, n, seed);
        log::push("info", format!("vision: {n} creatures, seed {seed}"));
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Nearest creature to (x, y) metres becomes the selection.
    pub fn select(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let p = Vec2::new(x, y);
        let mut best: Option<(f32, Entity)> = None;
        let mut q = w.query_filtered::<(Entity, &Transform2), With<Mind>>();
        for (e, t) in q.iter(w) {
            let d = t.pos.distance(p);
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, e));
            }
        }
        *w.resource_mut::<Selected>() = Selected(best.map(|(_, e)| e));
        if let Some((_, e)) = best {
            let index = w.get::<Mind>(e).map_or(0, |m| m.index);
            log::push("info", format!("vision: selected creature {index}"));
        }
    }

    pub fn deselect(&mut self) {
        *self.app.world_mut().resource_mut::<Selected>() = Selected(None);
    }

    /// Shift-click: a 1-texel body of target 0's colour, on that target's group's base layer.
    pub fn probe(&mut self, x: f32, y: f32) {
        let w = self.app.world_mut();
        let Some(e) = w.resource::<Selected>().0 else {
            log::push("warn", "vision: select a creature before dropping a probe");
            return;
        };
        let Some(info) = w.get::<Mind>(e).and_then(|m| m.infos.first().copied()) else {
            log::push("warn", "vision: the selected creature has no target 0");
            return;
        };
        w.spawn((
            Transform2 { pos: Vec2::new(x, y), size: 1.0, layer: info.group.base() },
            Render::new(info.colour),
            Probe,
        ));
        log::push("info", format!("vision: probe of target 0 colour at ({x:.1}, {y:.1}) m"));
    }

    /// Live config: slice interval (1 to 30 ticks) and range scale (0.5 to 2), applied to every creature.
    pub fn set_config(&mut self, every: u32, scale: f32) {
        let scale = scale.clamp(0.5, 2.0);
        let w = self.app.world_mut();
        w.resource_mut::<VisionConfig>().every = every.clamp(1, 30);
        w.resource_mut::<RangeScale>().0 = scale;
        let mut q = w.query::<(&Mind, &mut NearSightedVision)>();
        for (m, mut v) in q.iter_mut(w) {
            v.range = (m.base_range as f32 * scale).round().clamp(1.0, u16::MAX as f32) as u16;
        }
    }

    /// Panel numbers for the status line and the metrics box.
    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let (mut chasing, mut fleeing, mut wandering) = (0u32, 0u32, 0u32);
        let mut q = w.query::<&Mind>();
        for m in q.iter(w) {
            match m.state {
                State::Chasing => chasing += 1,
                State::Fleeing => fleeing += 1,
                State::Wandering => wandering += 1,
            }
        }
        let vm = *w.resource::<VisionMetrics>();
        let every = w.resource::<VisionConfig>().every;
        let scale = w.resource::<RangeScale>().0;
        let creatures = chasing + fleeing + wandering;
        let per = |x: f64| if vm.scans == 0 { Value::Null } else { json!(x / vm.scans as f64) };
        json!({
            "chasing": chasing,
            "fleeing": fleeing,
            "wandering": wandering,
            "creatures": creatures,
            "scans": vm.scans,
            "texels": vm.texels,
            "scan_ms": vm.scan_ms,
            "us_per_creature": per(vm.scan_ms * 1000.0),
            "texels_per_creature": per(vm.texels as f64),
            "every": every,
            "range_scale": scale,
        })
    }

    /// Every creature: position (m), range (texels), state code and whether it is selected.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query::<(Entity, &Transform2, &NearSightedVision, &Mind)>();
        let rows: Vec<Value> = q
            .iter(w)
            .map(|(e, t, v, m)| {
                json!({ "x": t.pos.x, "y": t.pos.y, "r": v.range, "s": m.state.code(), "sel": Some(e) == sel })
            })
            .collect();
        Value::Array(rows)
    }

    /// The selected creature: its circle, state, last scan and per-target results. Null when none.
    pub fn selected(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return Value::Null };
        let (Some(t), Some(v), Some(m)) = (w.get::<Transform2>(e), w.get::<NearSightedVision>(e), w.get::<Mind>(e)) else {
            return Value::Null;
        };
        let res = w.get::<VisionResult>(e).cloned().unwrap_or_default();
        let targets: Vec<Value> = m
            .infos
            .iter()
            .enumerate()
            .map(|(i, inf)| {
                let hit: Option<VisionHit> = res.hits.get(i).copied();
                json!({
                    "kind": inf.kind.label(),
                    "colour": hex_of(inf.colour.r, inf.colour.g, inf.colour.b),
                    "group": if inf.group == LayerGroup::Lower { "lower" } else { "higher" },
                    "count": hit.map_or(0, |h| h.count),
                    "nearest": hit.and_then(|h| h.nearest).map(|p| json!([p.x, p.y])),
                    "dist": hit.and_then(|h| h.dist.is_finite().then_some(h.dist)),
                })
            })
            .collect();
        json!({
            "index": m.index,
            "pos": [t.pos.x, t.pos.y],
            "range": v.range,
            "groups": match v.groups { Groups::Lower => "lower", Groups::Higher => "higher", Groups::Both => "both" },
            "state": m.state.code(),
            "scanned": res.scanned,
            "tick": res.tick,
            "targets": targets,
        })
    }

    /// RGBA bytes, 256 x 160 texels. view: "layer" (opt 0 Ground, 1 LowerGrass, 2 Crowd, 3 HigherGrass) or
    /// "seen" (opt 0 Lower, 1 Higher: grass on top). The selected creature's circle is lightened.
    pub fn view(&mut self, view: &str, opt: u32) -> Vec<u8> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let map = w.resource::<ColorMap>();
        let layer = Layer::from_index(opt as u8).unwrap_or(Layer::Ground);
        let group = if opt == 0 { LayerGroup::Lower } else { LayerGroup::Higher };
        let circle = selected_view(w);
        let mut pic = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let m = if view == "seen" {
                    map.seen_mask(group, x as u32, y as u32)
                } else {
                    map.layer(layer).mask.get(x as u32, y as u32)
                };
                let mut px = if m.is_empty() { DARK } else { mask_colour(m) };
                if circle.as_ref().is_some_and(|v| in_view(v, x, y)) {
                    px = px.map(|c| (c as f32 * 0.65 + 255.0 * 0.35) as u8);
                    px[3] = 255;
                }
                pic.extend_from_slice(&px);
            }
        }
        pic
    }
}
