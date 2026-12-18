//! Colour: presence per bucket on two layers, Lower (Ground + LowerGrass) and Higher (Crowd + HigherGrass). Each texel
//! holds a Presence32 (32 buckets x 4 bits). Every tick the fill runs in three passes on the checkerboard tile phases:
//! moving entities add, then grass cuts everything under it and adds itself, then rocks replace (rock_pass_system,
//! from the 1-bit RockBits map, grey by Perlin noise).

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::IVec2;
use ln_core::{ColorMask, Lod, LayerGroup, Render, Transform2, Vec2, WorldSize};
use lod::{LodState, LodTex, Reduce};

use crate::cover::{cover_hit, TexelCover};
use crate::plugin::MapsMetrics;
use crate::presence::Presence32;
use crate::shape::BlobShape;
use crate::rocks::{for_rock_texels, rock_bucket, RockBits, RockColour};
use crate::statics::MapStatic;
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use crate::write::{for_hi_texels, presence_of};

/// How much an entity hides what is under it on its layer: 0 = nothing, 1 = everything. Without the component the
/// default is grass: MapsPlugin.grass_hide; rocks 1.0; everything else 0.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ColourHide(pub f32);

/// Hide of grass without a ColourHide (MapsPlugin.grass_hide, 0.7 by default).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct GrassHide(pub f32);

/// What colour passes carry per entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColourItem {
    pub bucket: u8,
    pub cover: Option<TexelCover>,
    pub shape: Option<BlobShape>,
    pub hide: f32,
}

/// Index into ColorMap::layers: 0 Lower, 1 Higher.
fn group_index(g: LayerGroup) -> usize {
    match g {
        LayerGroup::Lower => 0,
        LayerGroup::Higher => 1,
    }
}

/// [Lower, Higher] colour textures.
#[derive(Resource)]
pub struct ColorMap {
    pub layers: [LodTex<Presence32>; 2],
}

impl ColorMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new(st, Presence32::default()), LodTex::new(st, Presence32::default())],
        }
    }

    /// The presence of a cell at its hi level (what the cell has, clamped). Zero outside the world.
    pub fn at(&self, st: &LodState, g: LayerGroup, cell: IVec2) -> Presence32 {
        self.at_level(st, g, Lod::L3, cell)
    }

    /// The presence of a cell at the wanted level, or the finest level that holds it when that is coarser.
    pub fn at_level(&self, st: &LodState, g: LayerGroup, want: Lod, cell: IVec2) -> Presence32 {
        self.layers[group_index(g)].sample(st, want, cell).map_or(Presence32::default(), |(p, _)| p)
    }

    /// A local detail (0 = coarsest ..= 3 = finest) resolved at the cell: the value and the level it came from.
    pub fn at_local(&self, st: &LodState, g: LayerGroup, cell: IVec2, local: u8) -> (Presence32, Lod) {
        self.layers[group_index(g)]
            .get_local(st, local, cell)
            .unwrap_or((Presence32::default(), Lod::L0))
    }

    /// The stored level-3 presence of a cell (the whole map with LOD off). Zero outside the texture.
    pub fn level3(&self, g: LayerGroup, cell: IVec2) -> Presence32 {
        self.layers[group_index(g)].texel_ref(Lod::L3, cell).clone()
    }

    /// The buckets with presence at the level-3 texel of a cell.
    pub fn level3_mask(&self, g: LayerGroup, cell: IVec2) -> ColorMask {
        self.level3(g, cell).mask()
    }

    /// Sum of the presence over the buckets in range, capped at 15.
    pub fn presence(&self, st: &LodState, g: LayerGroup, cell: IVec2, range: ColorMask) -> u8 {
        self.at(st, g, cell).in_range(range)
    }
}

/// Calls f(level, texel, count, cells per texel) for every texel of an entity's footprint at its hi level, where
/// count is the number of cells that pass the entity's cover and blob shape. Texels with count 0 are skipped.
fn texel_counts(
    st: &LodState,
    w: TileWriter,
    it: &BinItem<ColourItem>,
    mut f: impl FnMut(Lod, IVec2, u32, u32),
) {
    let (cover, shape, fp_raw) = (it.p.cover, it.p.shape, it.fp_raw);
    for_hi_texels(
        st,
        it.fp,
        |c| {
            w.check(c.x, c.y);
            let ok = cover.is_none_or(|cv| cover_hit(cv, c.x as u32, c.y as u32))
                && shape.is_none_or(|s| s.depth(fp_raw, c.x, c.y).is_some());
            if ok { 1.0 } else { 0.0 }
        },
        |k, t, sum, n2| {
            let count = sum as u32;
            if count > 0 {
                f(k, t, count, n2);
            }
        },
    );
}

/// Adds the entity's presence to its bucket on every texel it covers (moving entities and grass add pass).
fn add_colour(map: &mut ColorMap, st: &LodState, it: &BinItem<ColourItem>, w: TileWriter) {
    let g = group_index(it.layer.group());
    let tex = &mut map.layers[g];
    texel_counts(st, w, it, |k, t, count, n2| {
        tex.texel_mut(k, t).add(it.p.bucket, presence_of(count, n2));
    });
}

/// Grass cut pass: every texel the grass covers keeps 1 - hide x share of what is there.
fn cut_grass(map: &mut ColorMap, st: &LodState, it: &BinItem<ColourItem>, w: TileWriter, texels: &mut u64) {
    let g = group_index(it.layer.group());
    let tex = &mut map.layers[g];
    texel_counts(st, w, it, |k, t, count, n2| {
        let share = count as f32 / n2 as f32;
        tex.texel_mut(k, t).scale(1.0 - it.p.hide * share);
        *texels += 1;
    });
}

/// Clears both layers at every level.
fn clear_all(map: &mut ColorMap) {
    for l in map.layers.iter_mut() {
        for k in Lod::ALL {
            l.clear_level(k);
        }
    }
}

/// First colour pass: clears both layers, then every entity on Ground or Crowd that is not a rock adds its presence.
pub fn color_add_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    mut map: ResMut<ColorMap>,
    mut bins: Local<TileBins<ColourItem>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Render, Option<&TexelCover>, Option<&BlobShape>), Without<MapStatic>>,
) {
    clear_all(&mut map);
    bins.rebuild(
        *ws,
        0,
        q.iter().filter(|(_, t, ..)| !t.layer.is_grass()).map(|(e, t, r, c, s)| {
            (e, t.layer, t.pos, t.size, ColourItem { bucket: r.bucket(), cover: c.copied(), shape: s.copied(), hide: 0.0 })
        }),
    );
    m.oversize_color = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_colour(&mut map, &st, it, w));
}

/// Second colour pass: every grass entity, grass static or not. All grass cuts first, then all grass adds itself, so
/// a weed never cuts another weed's colour.
pub fn grass_pass_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    grass_hide: Res<GrassHide>,
    mut map: ResMut<ColorMap>,
    mut bins: Local<TileBins<ColourItem>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Render, Option<&TexelCover>, Option<&BlobShape>, Option<&ColourHide>)>,
) {
    let default_hide = grass_hide.0;
    bins.rebuild(
        *ws,
        0,
        q.iter().filter(|(_, t, ..)| t.layer.is_grass()).map(|(e, t, r, c, s, h)| {
            (
                e,
                t.layer,
                t.pos,
                t.size,
                ColourItem {
                    bucket: r.bucket(),
                    cover: c.copied(),
                    shape: s.copied(),
                    hide: h.map_or(default_hide, |h| h.0),
                },
            )
        }),
    );
    let mut texels = 0u64;
    run_fill(*ws, &bins, *mode, |it, w| cut_grass(&mut map, &st, it, w, &mut texels));
    run_fill(*ws, &bins, *mode, |it, w| add_colour(&mut map, &st, it, w));
    m.grass_texels = texels;
}

/// On/off per colour pass, for the testbed. Both on by default.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourPasses {
    pub grass: bool,
    pub rock: bool,
}

impl Default for ColourPasses {
    fn default() -> Self {
        Self { grass: true, rock: true }
    }
}

pub fn grass_on(p: Res<ColourPasses>) -> bool {
    p.grass
}

pub fn rock_on(p: Res<ColourPasses>) -> bool {
    p.rock
}

/// Third colour pass: every texel with rock at its hi level keeps 1 - count / cpt² of what is under it and adds its
/// grey bucket (Perlin shade at the texel centre) at ceil(15 x count / cpt²). Rocks replace only within their own
/// layer. Only texels with rock are touched.
pub fn rock_pass_system(st: Res<LodState>, bits: Res<RockBits>, rc: Res<RockColour>, mut map: ResMut<ColorMap>) {
    for g in 0..2 {
        let tex = &mut map.layers[g];
        for_rock_texels(&st, &bits, g, |k, t, count| {
            let n = k.cells_per_texel();
            let n2 = n * n;
            let centre = Vec2::new((t.x as u32 * n) as f32 + n as f32 * 0.5, (t.y as u32 * n) as f32 + n as f32 * 0.5);
            let p = tex.texel_mut(k, t);
            p.scale(1.0 - count as f32 / n2 as f32);
            p.add(rock_bucket(&rc, centre), presence_of(count, n2));
        });
    }
}

/// Last colour step: both layers downsample (Mean, rounded up) down to level 0.
pub fn color_downsample_system(st: Res<LodState>, mut map: ResMut<ColorMap>) {
    for l in map.layers.iter_mut() {
        l.downsample(&st, Reduce::Mean);
    }
}
