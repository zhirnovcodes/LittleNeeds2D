use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut};
use bevy_ecs::system::Local;
use ln_core::{ColorMask, LayerGroup, Layer, Render, Transform2};

use crate::cover::{cover_hit, TexelCover};
use crate::shape::BlobShape;
use crate::grid::{LayerGrid, WorldSize};
use crate::plugin::MapsMetrics;
use crate::statics::{MapStatic, StaticBase};
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};

/// What colour fills carry per entity: its bucket, the texel cover and the blob shape if it has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourItem {
    pub bucket: u8,
    pub cover: Option<TexelCover>,
    pub shape: Option<BlobShape>,
}

/// One layer's colour as viewers see it. Simulation data only: there is no display colour here;
/// renderers draw entities from their Transform2 and Render.
pub struct ColorLayer {
    /// OR of 1 << bucket of every entity covering the texel.
    pub mask: LayerGrid<ColorMask>,
}

impl ColorLayer {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            mask: LayerGrid::new(ws, ColorMask::EMPTY),
        }
    }
}

/// Four layers indexed by Layer as usize.
#[derive(bevy_ecs::resource::Resource)]
pub struct ColorMap {
    pub layers: [ColorLayer; 4],
}

impl ColorMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [ColorLayer::new(ws), ColorLayer::new(ws), ColorLayer::new(ws), ColorLayer::new(ws)],
        }
    }

    pub fn layer(&self, l: Layer) -> &ColorLayer {
        &self.layers[l.index()]
    }

    /// What a scanner of `group` sees: the grass layer's mask if non-zero, else the layer below.
    /// Lower: LowerGrass over Ground. Higher: HigherGrass over Crowd. Grass hides.
    pub fn seen_mask(&self, group: LayerGroup, x: u32, y: u32) -> ColorMask {
        let grass = self.layer(group.grass()).mask.get(x, y);
        if !grass.is_empty() {
            return grass;
        }
        self.layer(group.base()).mask.get(x, y)
    }

    /// Does any entity on layer `l` at texel (x, y) fall in `range`? Pass `ColorRange::to_mask()`,
    /// built once by the caller. Bucket-coarse: a range ending inside a bucket matches the whole bucket.
    pub fn cell_has(&self, l: Layer, x: u32, y: u32, range: ColorMask) -> bool {
        self.layer(l).mask.get(x, y).contains_any(range)
    }

    /// The same as `cell_has`, on what a scanner of `group` sees (grass hides the layer below).
    pub fn seen_cell_has(&self, group: LayerGroup, x: u32, y: u32, range: ColorMask) -> bool {
        self.seen_mask(group, x, y).contains_any(range)
    }
}

/// Paints every entity into the layers: its bucket bit is ORed into the mask, so every colour stays visible.
/// A texel its TexelCover rejects is skipped.
pub fn paint(layers: &mut [ColorLayer; 4], it: &BinItem<ColourItem>, w: TileWriter) {
    let lay = &mut layers[it.layer.index()];
    let bit = ColorMask::from_bucket(it.p.bucket);
    for (x, y) in it.fp.cells() {
        w.check(x, y);
        if let Some(c) = it.p.cover {
            if !cover_hit(c, x as u32, y as u32) {
                continue;
            }
        }
        if let Some(s) = it.p.shape {
            if s.depth(it.fp_raw, x, y).is_none() {
                continue;
            }
        }
        let i = lay.mask.idx(x as u32, y as u32);
        *lay.mask.at_mut(i) |= bit;
    }
}

/// Every tick: copy the static baseline, then paint the moving entities.
pub fn color_map_fill_system(
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    base: Res<StaticBase>,
    mut map: ResMut<ColorMap>,
    mut bins: Local<TileBins<ColourItem>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Render, Option<&TexelCover>), bevy_ecs::prelude::Without<MapStatic>>,
) {
    for l in 0..4 {
        map.layers[l].mask.copy_from(&base.color[l].mask);
    }
    bins.rebuild(
        *ws,
        0,
        q.iter().map(|(e, t, r, c)| (e, t.layer, t.pos, t.size, colour_item(r, c, None))),
    );
    m.oversize_color = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| paint(&mut map.layers, it, w));
}

/// The colour payload of one entity.
pub fn colour_item(r: &Render, cover: Option<&TexelCover>, shape: Option<&BlobShape>) -> ColourItem {
    ColourItem { bucket: r.bucket(), cover: cover.copied(), shape: shape.copied() }
}
