//! Grass: algae (lower-layer food) and weed (higher-layer comfort) as one kind of plant. A plant ages and grows taller:
//! it always stands on LowerGrass, and once it is tall enough it also reaches up into HigherGrass (a GrassTop child with
//! the same outline, colour and comfort, no food). It dies at max_age_s, regrows its nutrition, reproduces onto free
//! ground next to itself where the soil lets it (soil.rs), and waves: a new TexelCover seed now and then, so its colour is a
//! speckle. Plants never all update at once: the 64 x 64-cell chunks take turns (chunks_now).
//! See Documents/crates/sim-grass.html.
//!
//! The systems use nothing from sim except the GrassSettings and the Soil they are given, so this module can move to a flora crate
//! as it is. Counters go to GrassMetrics, which sim reads.

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::bundle::Bundle;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::lifecycle::Remove;
use bevy_ecs::observer::On;
use bevy_ecs::prelude::{Commands, IntoScheduleConfigs, Local, Query, Res, ResMut, SystemSet, With, Without};
use bevy_ecs::system::EntityCommands;
use bevy_ecs::world::EntityWorldMut;

use bevy_ecs::resource::Resource;
use ln_core::{every_ticks, texel_centre, to_texel, IVec2, Layer, Render, Rgba8, SimRng, SimTick, TickSet, Transform2, Vec2, TICK_HZ};
use maps::grid::{clamp_to_world, footprint_from_centre, footprint_raw, side};
use maps::{ComfortSource, Edible, MapStatic, StaticIndex, StillIndex, TexRect, TexelCover, WorldSize};

use crate::soil::Soil;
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

/// What the grass systems read while they run: the two kinds' settings and the three periods in ticks.
#[derive(Resource, Clone, Debug)]
pub struct GrassSettings {
    pub kinds: [GrassObj; 2],
    pub age_every: u32,
    pub seed_every: u32,
    pub wave_every: u32,
}

/// Counts for the report and the testbed.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct GrassMetrics {
    /// Plants per kind, counted once a second.
    pub count: [u32; 2],
    /// Share of the world area covered by each kind's footprints, counted once a second; seedlings add to it at once.
    /// The seeding compares it with seed_cap.
    pub cover: [f32; 2],
    pub seeded: u64,
    pub seed_blocked: u64,
    pub died_old: u64,
    /// Plants despawned by something other than age (actions eating them to 0).
    pub eaten: u64,
    /// Plants that got a new speckle.
    pub waved: u64,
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

/// Whether a plant of this height reaches up into HigherGrass (at or above high_at). Its own entity stays on LowerGrass.
pub fn is_tall(o: &GrassObj, height: f32) -> bool {
    height >= o.high_at
}

/// The part of a tall plant on HigherGrass: a child of the plant (despawned with it) with the plant's footprint, colour,
/// speckle and comfort, and no food. grass_age keeps it in step with the plant.
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassTop;

/// On a plant: its GrassTop, while it has one.
#[derive(Component, Clone, Copy, Debug)]
pub struct GrassTopRef(pub Entity);

/// The TexelCover share for a cover fraction (0 to 1), rounded to 0 to 255.
pub fn cover_share(cover: f32) -> u8 {
    (cover * 255.0).round().clamp(0.0, 255.0) as u8
}

/// A plant of `kind` at `pos` with footprint side `side` (texels), `age_s` old, its cover seeded with `seed`.
/// Height and colour follow from the age; it stands on LowerGrass (grass_age adds the top of a tall one). Add
/// `grass_extras` for Edible and ComfortSource (a bundle cannot hold optional components).
pub fn grass_bundle(kind: GrassKind, o: &GrassObj, pos: Vec2, side: f32, age_s: f32, seed: u32) -> impl Bundle {
    let height = (o.height.0 + o.height_per_s * age_s).min(o.height.1);
    (
        Transform2 { pos, size: side, layer: Layer::LowerGrass, rot: 0.0 },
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

/// Whose turn it is. The chunks of the still index take turns, so a period's work is spread evenly over its ticks and
/// each tick changes as few plants, and redoes as few map chunks, as it can. Chunks with the same turn lie far apart.
struct Turns {
    n: u64,
    step: u64,
}

impl Turns {
    fn new(chunks: u32) -> Self {
        let n = chunks as u64;
        // About 0.62 n, and with no common divisor with n, so c * step % n is every rank once.
        let gcd = |mut a: u64, mut b: u64| {
            while b > 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let mut step = (n * 618 / 1000).max(1);
        while gcd(step, n.max(1)) != 1 {
            step += 1;
        }
        Self { n, step }
    }

    /// The tick of the period (0..every) in which the chunk has its turn.
    fn turn(&self, chunk: u32, every: u32) -> u64 {
        (chunk as u64 * self.step % self.n) * every as u64 / self.n
    }
}

/// The chunks whose turn it is this tick, for work done once per `every` ticks.
pub fn chunks_now(index: &StillIndex, every: u32, tick: u64) -> impl Iterator<Item = u32> {
    let turns = Turns::new(index.chunks());
    (0..index.chunks()).filter(move |&c| turns.turn(c, every) == tick % every as u64)
}

/// Every tick, the plants of the chunks whose turn it is (each plant once per age_every ticks): grows, regrows nutrition,
/// and dies at max_age_s. Components are written only when a value really changes, so the maps redo only real changes.
pub fn grass_age(
    mut commands: Commands,
    settings: Res<GrassSettings>,
    tick: Res<SimTick>,
    index: Res<StillIndex>,
    mut m: ResMut<GrassMetrics>,
    mut plants: Query<(&mut Grass, &mut Transform2, &mut Render, Option<&mut Edible>, &TexelCover, Option<&ComfortSource>, Option<&GrassTopRef>)>,
    mut tops: Query<(&mut Transform2, &mut Render, &mut TexelCover), (With<GrassTop>, Without<Grass>)>,
) {
    let dt = settings.age_every as f32 / TICK_HZ as f32;
    for e in chunks_now(&index, settings.age_every, tick.0).flat_map(|c| index.at_home(c)) {
        let Ok((mut g, mut t, mut r, edible, cover, comfort, top)) = plants.get_mut(e.entity) else { continue };
        let o = &settings.kinds[g.kind.index()];
        let age = g.age_s + dt;
        if age >= o.max_age_s {
            commands.entity(e.entity).insert(DiedOld).despawn();
            m.died_old += 1;
            continue;
        }
        g.age_s = age;
        let height = (g.height + o.height_per_s * dt).min(o.height.1);
        g.height = height;
        let side = (t.size + o.size_per_s * dt).min(o.size.1);
        let colour = stage_colour(o, age);
        if t.size != side {
            t.size = side;
        }
        if r.color() != colour {
            r.set_color(colour);
        }
        // A tall plant reaches up into HigherGrass: its top follows its size, colour and speckle.
        match top.map(|r| r.0) {
            Some(te) => {
                if let Ok((mut tt, mut tr, mut tc)) = tops.get_mut(te) {
                    if tt.size != side {
                        tt.size = side;
                    }
                    if tr.color() != colour {
                        tr.set_color(colour);
                    }
                    if tc.seed != cover.seed {
                        *tc = *cover;
                    }
                }
            }
            None if is_tall(o, height) => {
                let mut top = commands.spawn((
                    Transform2 { pos: t.pos, size: side, layer: Layer::HigherGrass, rot: t.rot },
                    Render::new(colour),
                    MapStatic,
                    *cover,
                    GrassTop,
                    ChildOf(e.entity),
                ));
                if let Some(c) = comfort {
                    top.insert(*c);
                }
                let id = top.id();
                commands.entity(e.entity).insert(GrassTopRef(id));
            }
            None => {}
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

/// On a plant that died of age, just before it is despawned: so it is not counted as eaten.
#[derive(Component)]
pub struct DiedOld;

/// Observer: a plant went away. Anything but old age counts as eaten (actions despawn food at 0).
fn count_eaten(on: On<Remove<Grass>>, old: Query<(), With<DiedOld>>, mut m: ResMut<GrassMetrics>) {
    if !old.contains(on.entity) {
        m.eaten += 1;
    }
}

/// True if a seedling with this footprint has every cell in the world, on soil that lets it grow, and free: no other
/// plant, no rock, and none of the seedlings placed this tick.
fn fits(fp: TexRect, ws: WorldSize, soil: &Soil, index: &StillIndex, rocks: &StaticIndex, new: &[TexRect], buf: &mut Vec<u32>) -> bool {
    if !ws.rect().contains_rect(fp) || !fp.cells().all(|(x, y)| soil.grows(IVec2::new(x, y))) {
        return false;
    }
    if new.iter().any(|r| r.intersects(fp)) || index.grass_in(fp) {
        return false;
    }
    rocks.statics_in(fp, buf);
    !buf.iter().any(|&i| {
        let r = &rocks.entries[i as usize];
        footprint_raw(r.pos, r.size).intersects(fp)
    })
}

/// Reproduction, every tick for the chunks whose turn it is (each plant once per seed_every ticks). A mature plant rolls
/// seed_chance; a kind at its cap stops. A seedling goes on a free cell next to its parent (8 random tries) where the
/// soil lets grass grow. No fit counts as seed_blocked.
#[allow(clippy::too_many_arguments)]
pub fn grass_seed(
    mut commands: Commands,
    settings: Res<GrassSettings>,
    ws: Res<WorldSize>,
    tick: Res<SimTick>,
    soil: Res<Soil>,
    index: Res<StillIndex>,
    rocks: Res<StaticIndex>,
    mut m: ResMut<GrassMetrics>,
    mut rng: Local<SimRng>,
    mut cands: Local<Vec<IVec2>>,
    mut buf: Local<Vec<u32>>,
    plants: Query<(&Grass, &Transform2)>,
) {
    let ws = *ws;
    let mut new: Vec<TexRect> = Vec::new();
    for e in chunks_now(&index, settings.seed_every, tick.0).flat_map(|c| index.at_home(c)) {
        let Ok((g, t)) = plants.get(e.entity) else { continue };
        let (k, o) = (g.kind.index(), &settings.kinds[g.kind.index()]);
        if g.age_s < o.seed_age_s || rng.next_f32() >= o.seed_chance {
            continue;
        }
        let n0 = side(o.size.0) as f32;
        let share = n0 * n0 / ws.cells() as f32;
        if m.cover[k] + share > o.seed_cap {
            continue;
        }

        let parent = footprint_from_centre(clamp_to_world(to_texel(t.pos), ws), t.size);
        cands.clear();
        let ring = parent.expand(1).clip(ws).cells().filter(|&(x, y)| !parent.contains(x, y));
        cands.extend(ring.map(|(x, y)| IVec2::new(x, y)));
        let mut placed = None;
        if !cands.is_empty() {
            for _ in 0..8 {
                let c = cands[rng.range_u32(0, cands.len() as u32) as usize];
                if fits(footprint_from_centre(c, o.size.0), ws, &soil, &index, &rocks, &new, &mut buf) {
                    placed = Some(c);
                    break;
                }
            }
        }
        match placed {
            Some(c) => {
                let seed = rng.next_u32();
                let mut e = commands.spawn(grass_bundle(g.kind, o, texel_centre(c), o.size.0, 0.0, seed));
                grass_extras(o, o.size.0).insert_commands(&mut e);
                new.push(footprint_from_centre(c, o.size.0));
                m.cover[k] += share;
                m.seeded += 1;
                m.spawned += (o.size.0 * o.size.0 * o.nutrition_per_texel) as f64;
            }
            None => m.seed_blocked += 1,
        }
    }
}

/// Every tick, the plants of the chunks whose turn it is (each plant once per wave_every ticks): a new seed for the
/// plant's TexelCover (and its top's), so its painted speckle changes.
pub fn grass_wave(
    settings: Res<GrassSettings>,
    tick: Res<SimTick>,
    index: Res<StillIndex>,
    mut m: ResMut<GrassMetrics>,
    mut rng: Local<SimRng>,
    mut covers: Query<(&mut TexelCover, Option<&GrassTopRef>), With<Grass>>,
    mut tops: Query<&mut TexelCover, (With<GrassTop>, Without<Grass>)>,
) {
    for e in chunks_now(&index, settings.wave_every, tick.0).flat_map(|c| index.at_home(c)) {
        if let Ok((mut c, top)) = covers.get_mut(e.entity) {
            c.seed = rng.next_u32();
            if let Some(mut tc) = top.and_then(|t| tops.get_mut(t.0).ok()) {
                *tc = *c;
            }
            m.waved += 1;
        }
    }
}

/// Once a second, before the seeding that reads it: the counts and cover shares in GrassMetrics.
pub fn grass_count(ws: Res<WorldSize>, mut m: ResMut<GrassMetrics>, plants: Query<(&Grass, &Transform2)>) {
    let mut count = [0u32; 2];
    let mut area = [0f64; 2];
    for (g, t) in &plants {
        let n = side(t.size) as f64;
        count[g.kind.index()] += 1;
        area[g.kind.index()] += n * n;
    }
    m.count = count;
    m.cover = area.map(|a| (a / ws.cells() as f64) as f32);
}

/// Adds the grass systems. Needs MapsPlugin (the still index). Each system handles every plant once per its own period,
/// a few chunks per tick. Without a Soil resource grass grows everywhere.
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
        .add_observer(count_eaten);
        if !app.world().contains_resource::<Soil>() {
            app.insert_resource(Soil::ALL);
        }
        // After the maps: the systems read this tick's still index.
        app.configure_sets(FixedUpdate, GrassSet::Run.after(TickSet::Behaviour)).add_systems(
            FixedUpdate,
            (
                grass_age,
                // Tick 1 is the first one: the seeding never sees an empty count.
                grass_count.run_if(every_ticks(TICK_HZ as u64, 1)),
                grass_seed,
                grass_wave,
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
