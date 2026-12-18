//! Grass: algae (lower-layer food) and weed (higher-layer comfort) as one kind of plant. A plant ages, grows taller
//! (moving up to HigherGrass when it is tall enough), dies at max_age_s, regrows its nutrition, reproduces onto free
//! ground next to itself, and waves: each wave gives every plant a new TexelCover seed, so its colour is a speckle.
//! See Documents/crates/sim-grass.html.
//!
//! The systems use nothing from sim except the GrassSettings they are given, so this module can move to a flora crate
//! as it is. Counters go to GrassMetrics, which sim reads.

use std::collections::HashSet;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::bundle::Bundle;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::lifecycle::RemovedComponents;
use bevy_ecs::prelude::{Commands, IntoScheduleConfigs, Local, Query, Res, ResMut, SystemSet, With, Without};
use bevy_ecs::system::EntityCommands;
use bevy_ecs::world::EntityWorldMut;

use bevy_ecs::resource::Resource;
use ln_core::{every_ticks, texel_centre, to_texel, IVec2, Layer, Render, Rgba8, SimRng, Transform2, Vec2, TICK_HZ};
use maps::grid::{clamp_to_world, footprint_from_centre, footprint_raw, side};
use maps::{ComfortSource, Edible, MapStatic, TexRect, TexelCover, WorldSize};

use crate::tuning::GrassObj;

/// The two kinds of grass. The index is the position in GrassSettings::kinds and GrassMetrics::count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrassKind {
    Algae,
    Weed,
}

impl GrassKind {
    pub const ALL: [GrassKind; 2] = [GrassKind::Algae, GrassKind::Weed];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            GrassKind::Algae => "algae",
            GrassKind::Weed => "weed",
        }
    }
}

/// One plant. Its size is Transform2.size, its colour Render, its layer Transform2.layer.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Grass {
    pub kind: GrassKind,
    pub age_s: f32,
    pub height: f32,
}

/// What the grass systems read while they run: the two kinds' settings and the three cadences in ticks.
#[derive(Resource, Clone, Debug)]
pub struct GrassSettings {
    pub kinds: [GrassObj; 2],
    pub age_every: u32,
    pub seed_every: u32,
    pub wave_every: u32,
}

/// Counts for the report and the testbed. Nothing in the grass systems reads it.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct GrassMetrics {
    /// Plants per kind, refreshed at each wave.
    pub count: [u32; 2],
    /// Share of the world area covered by each kind's footprints, refreshed at each wave.
    pub cover: [f32; 2],
    pub seeded: u64,
    pub seed_blocked: u64,
    pub died_old: u64,
    /// Plants despawned by something other than age (actions eating them to 0).
    pub eaten: u64,
    pub waves: u64,
    /// Nutrition regrown by aging, and nutrition of the seedlings (food the grass adds to the world).
    pub regrown: f64,
    pub spawned: f64,
}

/// The set the three grass systems run in. SimPlugin orders it after decay.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrassSet {
    Run,
}

/// Colour at a given age: linear from colour_young at age 0 to colour_old at max_age_s, clamped.
pub fn stage_colour(o: &GrassObj, age_s: f32) -> Rgba8 {
    let f = if o.max_age_s > 0.0 { (age_s / o.max_age_s).clamp(0.0, 1.0) } else { 1.0 };
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * f).round().clamp(0.0, 255.0) as u8;
    let (y, d) = (o.colour_young, o.colour_old);
    Rgba8::new(lerp(y.r, d.r), lerp(y.g, d.g), lerp(y.b, d.b), lerp(y.a, d.a))
}

/// The layer for a height: HigherGrass at or above high_at, else LowerGrass.
pub fn layer_of(o: &GrassObj, height: f32) -> Layer {
    if height >= o.high_at { Layer::HigherGrass } else { Layer::LowerGrass }
}

/// The TexelCover share for a cover fraction (0 to 1), rounded to 0 to 255.
pub fn cover_share(cover: f32) -> u8 {
    (cover * 255.0).round().clamp(0.0, 255.0) as u8
}

/// A plant of `kind` at `pos` with footprint side `side` (texels), `age_s` old, its cover seeded with `seed`.
/// Height and colour follow from the age; the layer from the height. Add `grass_extras` for Edible and ComfortSource
/// (a bundle cannot hold optional components).
pub fn grass_bundle(kind: GrassKind, o: &GrassObj, pos: Vec2, side: f32, age_s: f32, seed: u32) -> impl Bundle {
    let height = (o.height.0 + o.height_per_s * age_s).min(o.height.1);
    (
        Transform2 { pos, size: side, layer: layer_of(o, height), rot: 0.0 },
        Render::new(stage_colour(o, age_s)),
        MapStatic,
        Grass { kind, age_s, height },
        TexelCover { share: cover_share(o.cover), seed },
    )
}

/// The optional components of a plant: Edible when the kind has nutrition, ComfortSource when it has comfort.
pub struct GrassExtras {
    pub edible: Option<Edible>,
    pub comfort: Option<ComfortSource>,
}

pub fn grass_extras(o: &GrassObj, side: f32) -> GrassExtras {
    GrassExtras {
        edible: (o.nutrition_per_texel > 0.0).then_some(Edible { nutrition: side * side * o.nutrition_per_texel }),
        comfort: (o.comfort != 0.0).then(|| ComfortSource::new(o.comfort)),
    }
}

impl GrassExtras {
    pub fn insert_world(self, e: &mut EntityWorldMut) {
        if let Some(x) = self.edible {
            e.insert(x);
        }
        if let Some(x) = self.comfort {
            e.insert(x);
        }
    }

    pub fn insert_commands(self, e: &mut EntityCommands) {
        if let Some(x) = self.edible {
            e.insert(x);
        }
        if let Some(x) = self.comfort {
            e.insert(x);
        }
    }
}

/// Every plant, every aging run (cadence age_every): grows, regrows nutrition, and dies at max_age_s. Transform2
/// and Render are written only when a value really changes, so the static re-bake sees only real changes.
pub fn grass_age(
    mut commands: Commands,
    settings: Res<GrassSettings>,
    mut m: ResMut<GrassMetrics>,
    mut removed: RemovedComponents<Grass>,
    mut own: Local<HashSet<Entity>>,
    mut plants: Query<(Entity, &mut Grass, &mut Transform2, &mut Render, Option<&mut Edible>)>,
) {
    // Despawns we made last run show up here; anything else was eaten (actions despawn food at 0).
    for e in removed.read() {
        if !own.remove(&e) {
            m.eaten += 1;
        }
    }
    own.clear();

    let dt = settings.age_every as f32 / TICK_HZ as f32;
    for (e, mut g, mut t, mut r, edible) in &mut plants {
        let o = &settings.kinds[g.kind.index()];
        let age = g.age_s + dt;
        if age >= o.max_age_s {
            commands.entity(e).despawn();
            own.insert(e);
            m.died_old += 1;
            continue;
        }
        g.age_s = age;
        let height = (g.height + o.height_per_s * dt).min(o.height.1);
        g.height = height;
        let side = (t.size + o.size_per_s * dt).min(o.size.1);
        let colour = stage_colour(o, age);
        let layer = layer_of(o, height);
        if t.size != side {
            t.size = side;
        }
        if t.layer != layer {
            t.layer = layer;
        }
        if r.color() != colour {
            r.set_color(colour);
        }
        if let Some(mut food) = edible {
            let max = side * side * o.nutrition_per_texel;
            if food.nutrition > 0.0 && food.nutrition < max {
                let add = (o.regen_per_s * dt * max).min(max - food.nutrition);
                food.nutrition += add;
                m.regrown += add as f64;
            }
        }
    }
}

fn mark(occ: &mut [bool], ws: WorldSize, fp: TexRect) {
    let w = ws.w as i32;
    for (x, y) in fp.clip(ws).cells() {
        occ[(y * w + x) as usize] = true;
    }
}

/// True if every texel of the seedling's footprint at centre `c` is in the world and free.
fn fits(occ: &[bool], ws: WorldSize, c: IVec2, size: f32) -> bool {
    let fp = footprint_from_centre(c, size);
    let w = ws.w as i32;
    if fp.x0 < 0 || fp.y0 < 0 || fp.x1 > w || fp.y1 > ws.h as i32 {
        return false;
    }
    fp.cells().all(|(x, y)| !occ[(y * w + x) as usize])
}

/// Reproduction, every seed_every ticks. Builds an occupancy grid (every static that is not grass, and every plant's
/// full footprint), then goes through the mature plants in random order. Each rolls seed_chance; a kind at its cap
/// stops. A seedling goes on a free texel next to its parent (8 random tries). No fit counts as seed_blocked.
pub fn grass_seed(
    mut commands: Commands,
    settings: Res<GrassSettings>,
    ws: Res<WorldSize>,
    mut m: ResMut<GrassMetrics>,
    mut rng: Local<SimRng>,
    mut occ: Local<Vec<bool>>,
    mut cands: Local<Vec<IVec2>>,
    statics: Query<&Transform2, (With<MapStatic>, Without<Grass>)>,
    plants: Query<(&Grass, &Transform2)>,
) {
    let ws = *ws;
    occ.clear();
    occ.resize(ws.cells(), false);
    for t in &statics {
        mark(&mut occ, ws, footprint_raw(t.pos, t.size));
    }

    let mut used = [0f32; 2];
    let mut list: Vec<(GrassKind, Vec2, f32, f32)> = Vec::new();
    for (g, t) in &plants {
        let n = side(t.size) as f32;
        used[g.kind.index()] += n * n;
        mark(&mut occ, ws, footprint_raw(t.pos, t.size));
        list.push((g.kind, t.pos, t.size, g.age_s));
    }

    let total = ws.cells() as f32;
    let mut order: Vec<usize> = (0..list.len()).collect();
    for i in (1..order.len()).rev() {
        let j = rng.range_u32(0, i as u32 + 1) as usize;
        order.swap(i, j);
    }

    for idx in order {
        let (kind, pos, size, age) = list[idx];
        let o = &settings.kinds[kind.index()];
        if age < o.seed_age_s || rng.next_f32() >= o.seed_chance {
            continue;
        }
        let n0 = side(o.size.0) as f32;
        let a0 = n0 * n0;
        let k = kind.index();
        if used[k] + a0 > o.seed_cap * total {
            continue;
        }

        let parent = footprint_from_centre(clamp_to_world(to_texel(pos), ws), size);
        cands.clear();
        let world = ws.rect();
        for (x, y) in parent.expand(1).cells() {
            if !parent.contains(x, y) && world.contains(x, y) {
                cands.push(IVec2::new(x, y));
            }
        }
        let mut placed = None;
        if !cands.is_empty() {
            for _ in 0..8 {
                let c = cands[rng.range_u32(0, cands.len() as u32) as usize];
                if fits(&occ, ws, c, o.size.0) {
                    placed = Some(c);
                    break;
                }
            }
        }
        match placed {
            Some(c) => {
                let seed = rng.next_u32();
                let mut e = commands.spawn(grass_bundle(kind, o, texel_centre(c), o.size.0, 0.0, seed));
                grass_extras(o, o.size.0).insert_commands(&mut e);
                mark(&mut occ, ws, footprint_from_centre(c, o.size.0));
                used[k] += a0;
                m.seeded += 1;
                m.spawned += (o.size.0 * o.size.0 * o.nutrition_per_texel) as f64;
            }
            None => m.seed_blocked += 1,
        }
    }
}

/// Cover per wave: a new seed for every plant's TexelCover, so the painted speckle changes. Also refreshes the
/// counts and cover shares in GrassMetrics.
pub fn grass_wave(
    ws: Res<WorldSize>,
    mut m: ResMut<GrassMetrics>,
    mut rng: Local<SimRng>,
    mut plants: Query<(&Grass, &Transform2, &mut TexelCover)>,
) {
    let mut count = [0u32; 2];
    let mut area = [0f32; 2];
    for (g, t, mut c) in &mut plants {
        c.seed = rng.next_u32();
        let k = g.kind.index();
        count[k] += 1;
        let n = side(t.size) as f32;
        area[k] += n * n;
    }
    let total = ws.cells() as f32;
    m.count = count;
    m.cover = [area[0] / total, area[1] / total];
    m.waves += 1;
}

/// Adds the grass systems. Each has its own cadence (ticks), checked with every_ticks like the other cadences.
pub struct GrassPlugin {
    pub kinds: [GrassObj; 2],
    /// (age, seed, wave) in ticks; each at least 1.
    pub every: (u32, u32, u32),
}

impl Plugin for GrassPlugin {
    fn build(&self, app: &mut App) {
        let (a, s, wv) = (self.every.0.max(1), self.every.1.max(1), self.every.2.max(1));
        app.insert_resource(GrassSettings {
            kinds: self.kinds.clone(),
            age_every: a,
            seed_every: s,
            wave_every: wv,
        })
        .init_resource::<GrassMetrics>()
        .add_systems(
            FixedUpdate,
            (
                grass_age.run_if(every_ticks(a as u64, 0)),
                grass_seed.run_if(every_ticks(s as u64, 0)),
                grass_wave.run_if(every_ticks(wv as u64, 0)),
            )
                .chain()
                .in_set(GrassSet::Run),
        );
    }
}

/// Grass counts by kind from the world (for the live line, the curve and the tests).
pub fn grass_counts(world: &mut bevy_ecs::world::World) -> [u32; 2] {
    let mut c = [0u32; 2];
    for g in world.query::<&Grass>().iter(world) {
        c[g.kind.index()] += 1;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_colour_runs_young_to_old_and_clamps() {
        let o = GrassObj::weed();
        assert_eq!(stage_colour(&o, 0.0), o.colour_young);
        assert_eq!(stage_colour(&o, o.max_age_s), o.colour_old);
        assert_eq!(stage_colour(&o, o.max_age_s * 3.0), o.colour_old);
    }
}
