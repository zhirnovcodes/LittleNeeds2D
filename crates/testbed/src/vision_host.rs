//! Vision tab: its own App (TimePlugin, CorePlugin, MapsPlugin, PhysicsPlugin, VisionPlugin). Creatures are
//! physics bodies with a NearSightedVision and targets: two chase targets (other creatures' colours) and
//! run-away targets (the colours of the creatures hunting them). A bridge turns each scan into a MoveIntent.
//! One creature in LONG_EVERY_NTH also has a LongRangeVision: when its near scan finds nothing, it heads for the nearest
//! chase target the long scan found. The targets and the moves are host-only; the crate only sees VisionTargets.

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::TimePlugin;
use lod::LodState;
use ln_core::{
    texel_centre, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, TickSet, Transform2,
    Lod, LongVisionResult, Vec2, VisionHit, VisionResult,
};
use maps::{footprint, ColorMap, Presence32, CollisionMask, MapStatic, MapsPlugin, WorldSize};
use physics::scenario::{spawn_body, spawn_rock};
use physics::{MoveIntent, PhysicsPlugin};
use serde_json::{json, Value};
use vision::{in_view, Groups, LongRangeVision, NearSightedVision, View, VisionConfig, VisionMetrics, VisionPlugin, VisionSet, VisionTarget, VisionTargets};

use crate::lod_host::whole_map;
use crate::physics_host::entities_picture;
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
/// One creature in this many has long-range vision.
const LONG_EVERY_NTH: u32 = 10;
/// Long range as a multiple of the creature's near range.
const LONG_RANGE: u16 = 3;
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
    /// Heading for a target only the long-range scan sees.
    Seeking,
    Fleeing,
}

impl State {
    fn code(self) -> &'static str {
        match self {
            State::Wandering => "wander",
            State::Chasing => "chase",
            State::Seeking => "seek",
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
    mut q: Query<(Entity, &Transform2, &VisionResult, Option<&LongVisionResult>, &mut Mind)>,
) {
    let now = tick.0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let bounds = (Vec2::splat(0.5), Vec2::new(wm - 0.5, hm - 0.5));
    for (e, t, res, long, mut mind) in &mut q {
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

        // The nearest chase target of the last long-range scan.
        let far = long.and_then(|l| {
            let hits = mind.infos.iter().zip(&l.hits).filter(|(inf, _)| inf.kind == Kind::Chase);
            hits.filter_map(|(_, h)| h.nearest.map(|at| (h.dist, at))).min_by(|a, b| a.0.total_cmp(&b.0))
        });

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
        } else if let Some((_, at)) = far {
            mind.wander = None;
            (State::Seeking, texel_centre(at), FULL_SPEED)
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
        world.spawn((Transform2 { pos, size, layer, rot: 0.0 }, Render::new(colour), MapStatic));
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
        if i % LONG_EVERY_NTH == 0 {
            world.entity_mut(e).insert(LongRangeVision { range: range * LONG_RANGE, groups, refine_k: 4 });
        }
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

/// The page's group option: 0 Lower, 1 Higher.
fn group_of(opt: u32) -> LayerGroup {
    if opt == 0 { LayerGroup::Lower } else { LayerGroup::Higher }
}

/// The colours of a texel mixed by their presence, over the dark background by how much of the texel is filled.
pub(crate) fn presence_colour(p: Presence32) -> [u8; 4] {
    if p.bits() == 0 {
        return DARK;
    }
    let (mut sum, mut total) = ([0u32; 3], 0u32);
    for b in 0..32u8 {
        let n = p.get(b) as u32;
        let (r, g, bl) = swatch(b);
        sum = [sum[0] + r as u32 * n, sum[1] + g as u32 * n, sum[2] + bl as u32 * n];
        total += n;
    }
    let filled = total.min(15) as f32 / 15.0;
    let mix = |i: usize| (DARK[i] as f32 * (1.0 - filled) + sum[i] as f32 / total as f32 * filled) as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// The App, with all 4 levels over the whole map.
fn build_app(seed: u64) -> App {
    let (settings, viewport) = whole_map();
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, lod: settings, ..MapsPlugin::default() })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(VisionPlugin)
        .insert_resource(Selected::default())
        .insert_resource(RangeScale(1.0))
        .insert_resource(viewport)
        .add_systems(FixedUpdate, bridge_system.after(VisionSet::Scan).in_set(TickSet::Behaviour));
    // Startup allocates the LOD textures: run it now, so reads before the first frame see the textures.
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

pub struct VisionHost {
    pub app: App,
    pub resumed: bool,
    n: u32,
    seed: u64,
    /// The level the map is shown at, 0..=3.
    level: u32,
}

impl VisionHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut host = VisionHost { app: build_app(seed), resumed: true, n, seed, level: 3 };
        host.respawn(n, seed);
        host
    }

    pub fn set_level(&mut self, level: u32) {
        self.level = level.min(3);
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
            Transform2 { pos: Vec2::new(x, y), size: 1.0, layer: info.group.base(), rot: 0.0 },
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
        let mut q = w.query::<(&Mind, &mut LongRangeVision)>();
        for (m, mut v) in q.iter_mut(w) {
            v.range = ((m.base_range * LONG_RANGE) as f32 * scale).round() as u16;
        }
    }

    /// Panel numbers for the status line and the metrics box.
    pub fn metrics(&mut self) -> Value {
        let w = self.app.world_mut();
        let (mut chasing, mut seeking, mut fleeing, mut wandering, mut long) = (0u32, 0u32, 0u32, 0u32, 0u32);
        let mut q = w.query::<(&Mind, Option<&LongRangeVision>)>();
        for (m, l) in q.iter(w) {
            long += l.is_some() as u32;
            match m.state {
                State::Chasing => chasing += 1,
                State::Seeking => seeking += 1,
                State::Fleeing => fleeing += 1,
                State::Wandering => wandering += 1,
            }
        }
        let vm = *w.resource::<VisionMetrics>();
        let every = w.resource::<VisionConfig>().every;
        let scale = w.resource::<RangeScale>().0;
        let creatures = chasing + seeking + fleeing + wandering;
        let per = |x: f64| if vm.scans == 0 { Value::Null } else { json!(x / vm.scans as f64) };
        json!({
            "chasing": chasing,
            "seeking": seeking,
            "long_creatures": long,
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
            "level": self.level,
            "texels_per_level": vm.texels_per_level,
            "long_scans": vm.long_scans,
            "long_texels": vm.long_texels,
            "long_ms": vm.long_ms,
        })
    }

    /// Every creature: position (m), range and long range (cells; 0 = none), group (0 Lower, 1 Higher), state code and
    /// whether it is selected.
    pub fn creatures(&mut self) -> Value {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query::<(Entity, &Transform2, &NearSightedVision, Option<&LongRangeVision>, &Mind)>();
        let rows: Vec<Value> = q
            .iter(w)
            .map(|(e, t, v, l, m)| {
                json!({ "x": t.pos.x, "y": t.pos.y, "r": v.range, "l": l.map_or(0, |l| l.range),
                    "g": if t.layer.group() == LayerGroup::Lower { 0 } else { 1 }, "s": m.state.code(), "sel": Some(e) == sel })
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
                    "count": hit.map_or(0.0, |h| h.count),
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

    /// RGBA bytes, 256 x 160 cells: the entities of one group (0 Lower, 1 Higher).
    pub fn entities_view(&mut self, group: u32) -> Vec<u8> {
        let g = group_of(group);
        entities_picture(&mut self.app, |t, _| t.layer.group() == g)
    }

    /// RGBA bytes, 256 x 160 cells: the colours creatures see in one group (0 Lower, 1 Higher), at the picked level. Every
    /// cell shows the texel that holds it: its colours mixed by their share, darker the less of it is filled. The selected
    /// creature's circle is lightened.
    pub fn view(&self, group: u32) -> Vec<u8> {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        let map = w.resource::<ColorMap>();
        let st = w.resource::<LodState>();
        let want = Lod::ALL[self.level as usize];
        let group = group_of(group);
        let circle = selected_view(w);
        let mut pic = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                let cell = ln_core::IVec2::new(x, y);
                let mut px = presence_colour(map.at_level(st, group, want, cell));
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

/// One texel a scan reads: its corner cell, cells per side, level, and per target the weight it adds
/// (presence in the target's buckets / 15 x cells per texel squared). The viewer's own presence is not
/// subtracted here (the crate does that at coarse levels).
struct ReadTexel {
    corner: IVec2,
    cpt: i32,
    lod: Lod,
    weights: Vec<f32>,
    /// Squared distance of the texel centre from the view centre (cells).
    d2: f32,
}

/// The texels of `levels` a scan of `view` reads, in the scan's order: the texel's centre is in the circle and, with
/// `hi_only` (the near scan), its corner is at its own hi level. The long scan's coarse pass reads its level everywhere. Own footprint cells are skipped at the finest level.
fn read_texels(map: &ColorMap, st: &LodState, ws: WorldSize, view: &View, targets: &[(ColorMask, LayerGroup)], levels: &[Lod], hi_only: bool) -> Vec<ReadTexel> {
    let r = view.r2.sqrt();
    let (cx, cy) = (view.centre.x, view.centre.y);
    let x0 = ((cx - r).floor() as i32 - 1).max(0);
    let y0 = ((cy - r).floor() as i32 - 1).max(0);
    let x1 = ((cx + r).ceil() as i32 + 1).min(ws.w as i32);
    let y1 = ((cy + r).ceil() as i32 + 1).min(ws.h as i32);
    let mut out = Vec::new();
    for &k in levels {
        let shift = k.shift();
        let cpt = k.cells_per_texel() as i32;
        let n2 = (cpt * cpt) as f32;
        for ty in (y0 >> shift)..=((y1 - 1) >> shift) {
            for tx in (x0 >> shift)..=((x1 - 1) >> shift) {
                let corner = IVec2::new(tx << shift, ty << shift);
                if !st.has(k, corner) || (hi_only && st.hi_at(corner) != k) {
                    continue;
                }
                let mx = (tx as f32 + 0.5) * cpt as f32;
                let my = (ty as f32 + 0.5) * cpt as f32;
                let d2 = (mx - cx) * (mx - cx) + (my - cy) * (my - cy);
                if d2 > view.r2 {
                    continue;
                }
                let own = view.own;
                let overlaps = own.x0 < corner.x + cpt && corner.x < own.x1 && own.y0 < corner.y + cpt && corner.y < own.y1;
                if k == Lod::L3 && overlaps {
                    continue;
                }
                let weights = targets
                    .iter()
                    .map(|(mask, g)| map.at_level(st, *g, k, corner).in_range(*mask) as f32 / 15.0 * n2)
                    .collect();
                out.push(ReadTexel { corner, cpt, lod: k, weights, d2 });
            }
        }
    }
    out
}

fn texel_json(t: &ReadTexel) -> Value {
    json!({
        "x0": t.corner.x, "y0": t.corner.y, "x1": t.corner.x + t.cpt, "y1": t.corner.y + t.cpt,
        "lod": t.lod.0, "w": t.weights,
    })
}

impl VisionHost {
    /// The selected creature's near scan: every texel it reads with its level and per-target weights.
    pub fn texels(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return json!({ "texels": [] }) };
        let (Some(t), Some(v)) = (w.get::<Transform2>(e), w.get::<NearSightedVision>(e)) else {
            return json!({ "texels": [] });
        };
        let targets: Vec<(ColorMask, LayerGroup)> =
            w.get::<VisionTargets>(e).map(|x| x.0.iter().map(|t| (t.mask, t.group)).collect()).unwrap_or_default();
        let ws = *w.resource::<WorldSize>();
        let st = w.resource::<LodState>();
        let map = w.resource::<ColorMap>();
        let view = View::new(t.pos, v.range, footprint(t.pos, t.size, ws));
        let levels: Vec<Lod> = [Lod::L3, Lod::L2, Lod::L1, Lod::L0]
            .into_iter()
            .filter(|k| if st.enabled { st.levels[k.0 as usize].active } else { *k == Lod::L3 })
            .collect();
        let texels: Vec<Value> = read_texels(map, st, ws, &view, &targets, &levels, true).iter().map(texel_json).collect();
        json!({ "texels": texels, "range": v.range, "centre": [t.pos.x * 10.0, t.pos.y * 10.0] })
    }

    /// Selects the next creature with long-range vision (in spawn order, round to the first).
    pub fn select_long(&mut self) {
        let sel = self.app.world().resource::<Selected>().0;
        let w = self.app.world_mut();
        let mut q = w.query_filtered::<(Entity, &Mind), With<LongRangeVision>>();
        let mut all: Vec<(u32, Entity)> = q.iter(w).map(|(e, m)| (m.index, e)).collect();
        all.sort_unstable_by_key(|x| x.0);
        let now = sel.and_then(|e| all.iter().position(|x| x.1 == e));
        let next = now.map_or(0, |i| (i + 1) % all.len().max(1));
        if let Some(&(_, e)) = all.get(next) {
            w.resource_mut::<Selected>().0 = Some(e);
        }
    }

    /// The long-range search of the selected creature, when it has one: the coarse candidates (level 0 texels with target 0's weight
    /// above zero, nearest first; the first refine_k are refined) and the refined hit (LongVisionResult).
    /// With LOD off the coarse pass is level 3, as in the crate.
    pub fn long(&self) -> Value {
        let w = self.app.world();
        let Some(e) = w.resource::<Selected>().0 else { return json!({ "on": false }) };
        let Some(lr) = w.get::<LongRangeVision>(e).copied() else { return json!({ "on": false }) };
        let Some(t) = w.get::<Transform2>(e) else { return json!({ "on": false }) };
        // The chase target shown: the one with the nearest long hit, else the first on the layers it looks at.
        let result = w.get::<LongVisionResult>(e);
        let dist = |i: usize| result.and_then(|r| r.hits.get(i)).filter(|h| h.nearest.is_some()).map_or(f32::INFINITY, |h| h.dist);
        let shown = match (w.get::<VisionTargets>(e), w.get::<Mind>(e)) {
            (Some(ts), Some(m)) => (0..ts.0.len().min(m.infos.len()))
                .filter(|&i| m.infos[i].kind == Kind::Chase && lr.groups.includes(ts.0[i].group))
                .min_by(|&a, &b| dist(a).total_cmp(&dist(b)))
                .map(|i| (i, (ts.0[i].mask, ts.0[i].group))),
            _ => None,
        };
        let targets: Vec<(ColorMask, LayerGroup)> = shown.iter().map(|s| s.1).collect();
        let name = shown.map(|(i, (_, g))| format!("target {i} ({})", if g == LayerGroup::Lower { "lower" } else { "higher" }));
        let ws = *w.resource::<WorldSize>();
        let st = w.resource::<LodState>();
        let map = w.resource::<ColorMap>();
        let coarse = if st.enabled { Lod::L0 } else { Lod::L3 };
        let view = View::new(t.pos, lr.range, footprint(t.pos, t.size, ws));
        let mut cands: Vec<ReadTexel> = read_texels(map, st, ws, &view, &targets, &[coarse], false)
            .into_iter()
            .filter(|c| c.weights.first().is_some_and(|w| *w > 0.0))
            .collect();
        cands.sort_by(|a, b| a.d2.total_cmp(&b.d2));
        let refine_k = lr.refine_k.min(8) as usize;
        let candidates: Vec<Value> = cands
            .iter()
            .take(64)
            .enumerate()
            .map(|(i, c)| {
                let mut j = texel_json(c);
                j["refine"] = json!(i < refine_k);
                j
            })
            .collect();
        let hit = shown.and_then(|(i, _)| result.and_then(|r| r.hits.get(i).cloned()));
        let hit_json = match hit {
            Some(h) => json!({
                "nearest": h.nearest.map(|n| [n.x, n.y]), "dist": h.dist, "lod": h.lod.0, "count": h.count,
            }),
            None => Value::Null,
        };
        json!({
            "on": true,
            "target": name,
            "range": lr.range,
            "centre": [t.pos.x * 10.0, t.pos.y * 10.0],
            "coarse": coarse.0,
            "candidates": candidates,
            "hit": hit_json,
        })
    }
}
