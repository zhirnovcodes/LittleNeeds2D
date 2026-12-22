//! Colour: presence per bucket on two layers, Lower (Ground + LowerGrass) and Higher (Crowd + HigherGrass). Each texel
//! holds a Presence32 (32 buckets x 4 bits). Moving entities add, then grass cuts what is under it and adds
//! itself, then rocks replace (from the 1-bit RockBits map, grey by Perlin noise). The grass and rock part is kept (see
//! still.rs) and redone only in chunks where it changed, so a tick puts down only what moves.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::IVec2;
use ln_core::{ColorMask, Lod, LayerGroup, Render, TexRect, Transform2, Vec2, WorldSize};
use lod::{LodState, LodTex, Reduce};

use crate::cover::{cover_hit, TexelCover};
use crate::plugin::MapsMetrics;
use crate::presence::Presence32;
use crate::shape::BlobShape;
use crate::rocks::{rock_bucket, RockBits, RockColour};
use crate::statics::MapStatic;
use crate::still::{cut, finish_chunk, for_texels, texels_of, StillIndex, StillMaps, LOOK};
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use crate::write::{for_hi_texels, presence_of};

/// How much an entity hides what is under it on its layer: 0 = nothing, 1 = everything. Without the component the
/// default is grass: MapsPlugin.grass_hide; rocks 1.0; everything else 0.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ColourHide(pub f32);

/// Hide of grass without a ColourHide (MapsPlugin.grass_hide, 0.7 by default).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct GrassHide(pub f32);

/// What the colour fill carries per moving entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColourItem {
    pub bucket: u8,
    pub cover: Option<TexelCover>,
    pub shape: Option<BlobShape>,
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

    /// The stored level-3 presence of a cell (the whole map at level 3 when zone A covers it). Zero outside the texture.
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
            covers(cover, shape, fp_raw, c.x, c.y)
        },
        |k, t, sum, n2| {
            let count = sum as u32;
            if count > 0 {
                f(k, t, count, n2);
            }
        },
    );
}

/// The colour settings, read once per fill.
struct Look {
    grass_hide: f32,
    rock: RockColour,
    passes: ColourPasses,
}

/// 1 when the entity's cover and blob shape paint the cell, else 0.
fn covers(cover: Option<TexelCover>, shape: Option<BlobShape>, fp_raw: TexRect, x: i32, y: i32) -> f32 {
    let ok = cover.is_none_or(|cv| cover_hit(cv, x as u32, y as u32)) && shape.is_none_or(|s| s.depth(fp_raw, x, y).is_some());
    if ok { 1.0 } else { 0.0 }
}

/// Redoes the grass and rocks of one chunk, in the still maps and in the map. Grass cuts what moves under it and adds
/// itself. Rocks then replace: they keep 1 - count / cpt² of what is there and add their grey bucket (Perlin shade at the
/// texel centre) at ceil(15 x count / cpt²). Grass never cuts other grass, and rocks work within their own layer.
/// Returns the texels the grass wrote.
fn redo_chunk(c: u32, st: &LodState, index: &StillIndex, still: &mut StillMaps, map: &mut ColorMap, bits: &RockBits, look: &Look) -> u64 {
    let mut texels = 0;
    let rect = index.rect(c);
    let k = st.hi_at(IVec2::new(rect.x0, rect.y0));
    let n = k.cells_per_texel();
    let n2 = n * n;
    for (g, group) in [LayerGroup::Lower, LayerGroup::Higher].into_iter().enumerate() {
        let (keep, colour) = (&mut still.keep[g], &mut still.colour[g]);
        for (x, y) in texels_of(k, rect).cells() {
            let t = IVec2::new(x, y);
            *keep.texel_mut(k, t) = 1.0;
            *colour.texel_mut(k, t) = Presence32::default();
        }
        if look.passes.grass {
            for e in index.touching(c).filter(|e| e.layer.is_grass() && e.layer.group() == group) {
                let Some(bucket) = e.bucket else { continue };
                let hide = e.hide.unwrap_or(look.grass_hide);
                for_texels(k, cut(e.fp, rect), |x, y| covers(e.cover, e.shape, e.fp_raw, x, y), |t, sum| {
                    let count = sum as u32;
                    if count > 0 {
                        *keep.texel_mut(k, t) *= 1.0 - hide * (count as f32 / n2 as f32);
                        colour.texel_mut(k, t).add(bucket, presence_of(count, n2));
                        texels += 1;
                    }
                });
            }
        }
        if look.passes.rock {
            for (x, y) in texels_of(k, rect).cells() {
                let t = IVec2::new(x, y);
                let count = bits.count(group, k, t);
                if count == 0 {
                    continue;
                }
                let left = 1.0 - count as f32 / n2 as f32;
                let centre = (t * n as i32).as_vec2() + Vec2::splat(n as f32 * 0.5);
                *keep.texel_mut(k, t) *= left;
                let p = colour.texel_mut(k, t);
                p.scale(left);
                p.add(rock_bucket(&look.rock, centre), presence_of(count, n2));
            }
        }
        finish_chunk(colour, &mut map.layers[g], rect, k, Reduce::Mean);
    }
    texels
}

/// Every tick: takes last tick's moving entities off the map, redoes the chunks whose grass or rocks changed, and adds
/// every entity on Ground or Crowd that is not a rock. Then only the coarser texels above those entities are redone.
/// The result is that of a full fill: moving entities, cut by the grass, then the grass, then the rocks.
#[allow(clippy::too_many_arguments)]
pub fn color_fill_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    looks: (Res<GrassHide>, Res<RockColour>, Res<ColourPasses>),
    bits: Res<RockBits>,
    index: Res<StillIndex>,
    mut still: ResMut<StillMaps>,
    mut map: ResMut<ColorMap>,
    mut bins: Local<TileBins<ColourItem>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Render, Option<&TexelCover>, Option<&BlobShape>), Without<MapStatic>>,
) {
    let (still, map, st) = (&mut *still, &mut *map, &*st);
    for g in 0..2 {
        still.touched_colour[g].undo(&mut map.layers[g], &still.colour[g]);
    }
    let look = Look { grass_hide: looks.0 .0, rock: *looks.1, passes: *looks.2 };
    m.grass_texels = 0;
    for i in 0..still.todo.len() {
        let (c, what) = still.todo[i];
        if what & LOOK != 0 {
            m.grass_texels += redo_chunk(c, st, &index, still, map, &bits, &look);
        }
    }

    bins.rebuild(
        *ws,
        0,
        q.iter().filter(|(_, t, ..)| !t.layer.is_grass()).map(|(e, t, r, c, s)| {
            (e, t.layer, t.pos, t.size, ColourItem { bucket: r.bucket(), cover: c.copied(), shape: s.copied() })
        }),
    );
    m.oversize_color = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| {
        let g = group_index(it.layer.group());
        let (tex, touched) = (&mut map.layers[g], &mut still.touched_colour[g]);
        texel_counts(st, w, it, |k, t, count, n2| {
            if touched.mark(tex, k, t) {
                *tex.texel_mut(k, t) = Presence32::default();
            }
            tex.texel_mut(k, t).add(it.p.bucket, presence_of(count, n2));
        });
    });
    for g in 0..2 {
        let (tex, touched) = (&mut map.layers[g], &mut still.touched_colour[g]);
        for k in Lod::ALL {
            for &t in touched.at(k) {
                let p = tex.texel_mut(k, t);
                p.scale(*still.keep[g].texel_ref(k, t));
                p.add_all(still.colour[g].texel_ref(k, t));
            }
        }
        touched.raise(tex, Reduce::Mean);
    }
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
