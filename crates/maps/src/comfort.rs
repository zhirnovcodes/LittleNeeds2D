//! Comfort: a signed value per collision group, on levels 0 and 1 only (COMFORT_TOP). Each source adds its value to the
//! texels of its footprint, and half of it to the ring around (as v0). Non-grass statics live in the baseline
//! (StaticBase.comfort), grass is added to it per chunk when it changes (still.rs), and moving sources are added every n
//! ticks.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::IVec2;
use ln_core::{Lod, TexRect, Transform2, WorldSize};
use lod::{LodState, LodTex, Reduce};

use crate::density::{collision_of, CollisionLayer};
use crate::plugin::MapsMetrics;
use crate::statics::{MapStatic, StaticBase};
use crate::still::{cut, finish_chunk, for_texels, texels_of, StillIndex, StillMaps, LOOK};
use crate::tiles::{run_fill, FillMode, TileBins};
use crate::write::for_hi_texels_upto;

/// The finest level comfort has. Level 2 and 3 comfort textures are not allocated: a cell's comfort is written and read
/// at level_at.
pub const COMFORT_TOP: Lod = Lod::L1;

/// Adds comfort around the entity. Clamped to -1..=1 by the constructor.
#[derive(Component, Clone, Copy, Debug)]
pub struct ComfortSource(pub f32);

impl ComfortSource {
    pub fn new(v: f32) -> Self {
        Self(if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 })
    }
}

/// Comfort per collision layer, on levels 0 and 1. Stored unclamped; read() clamps.
#[derive(Resource)]
pub struct ComfortMap {
    pub layers: [LodTex<f32>; 2],
}

impl ComfortMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new_upto(st, 0.0, COMFORT_TOP), LodTex::new_upto(st, 0.0, COMFORT_TOP)],
        }
    }

    /// The level a cell's comfort is written and read at: min(hi_at, COMFORT_TOP).
    pub fn level_at(st: &LodState, cell: IVec2) -> Lod {
        st.hi_at(cell).min(COMFORT_TOP)
    }

    /// Comfort at a cell, at level_at. Clamped to -1..=1.
    pub fn read(&self, st: &LodState, cl: CollisionLayer, cell: IVec2) -> f32 {
        self.read_at(st, cl, COMFORT_TOP, cell)
    }

    /// Comfort at a cell read at the wanted level, or the finest level that holds the cell when that is coarser (never
    /// finer than COMFORT_TOP). Clamped to -1..=1.
    pub fn read_at(&self, st: &LodState, cl: CollisionLayer, want: Lod, cell: IVec2) -> f32 {
        self.layers[cl as usize]
            .sample(st, want.min(COMFORT_TOP), cell)
            .map_or(0.0, |(v, _)| v)
            .clamp(-1.0, 1.0)
    }
}

/// A source's value on its footprint, half of it outside (the ring).
fn ring_value(v: f32, fp: TexRect, x: i32, y: i32) -> f32 {
    if fp.contains(x, y) { v } else { v * 0.5 }
}

/// Every n ticks, and when a still chunk changed: takes the moving sources off the map, redoes the changed chunks (the
/// statics baseline plus the grass), and adds the moving sources again. A source gives its value to the cells of its
/// footprint and half of it to the 1-cell ring; each texel gets the mean over its cells (a cell finer than COMFORT_TOP
/// counts in its COMFORT_TOP texel). A source on a grass layer writes its group's collision map.
#[allow(clippy::too_many_arguments)]
pub fn comfort_map_fill_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    base: Res<StaticBase>,
    index: Res<StillIndex>,
    mut still: ResMut<StillMaps>,
    mut map: ResMut<ComfortMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &ComfortSource), Without<MapStatic>>,
) {
    let ws = *ws;
    let (still, map, st) = (&mut *still, &mut *map, &*st);
    for c in 0..2 {
        still.touched_comfort[c].undo(&mut map.layers[c], &still.comfort[c]);
    }
    for &(c, _) in still.todo.iter().filter(|(_, what)| what & LOOK != 0) {
        let rect = index.rect(c);
        let k = ComfortMap::level_at(st, IVec2::new(rect.x0, rect.y0));
        let n2 = (k.cells_per_texel() * k.cells_per_texel()) as f32;
        for g in 0..2 {
            let tex = &mut still.comfort[g];
            for (x, y) in texels_of(k, rect).cells() {
                let t = IVec2::new(x, y);
                *tex.texel_mut(k, t) = *base.comfort[g].texel_ref(k, t);
            }
            for e in index.touching(c) {
                if e.comfort == 0.0 || !e.layer.is_grass() || collision_of(e.layer.group()) as usize != g {
                    continue;
                }
                let region = cut(e.fp_raw.expand(1), rect);
                for_texels(k, region, |x, y| ring_value(e.comfort, e.fp, x, y), |t, sum| *tex.texel_mut(k, t) += sum / n2);
            }
            finish_chunk(tex, &mut map.layers[g], rect, k, Reduce::Mean);
        }
    }

    let moving = q.iter().filter(|(_, t, _)| !t.layer.is_grass());
    bins.rebuild(ws, 1, moving.map(|(e, t, s)| (e, t.layer, t.pos, t.size, s.0)));
    m.oversize_comfort = bins.oversize.len() as u32;
    run_fill(ws, &bins, *mode, |it, w| {
        let g = collision_of(it.layer.group()) as usize;
        let (tex, touched) = (&mut map.layers[g], &mut still.touched_comfort[g]);
        for_hi_texels_upto(
            st,
            it.fp_raw.expand(1).clip(ws),
            COMFORT_TOP,
            |c| {
                w.check(c.x, c.y);
                ring_value(it.p, it.fp, c.x, c.y)
            },
            |k, t, sum, n2| {
                touched.mark(tex, k, t);
                *tex.texel_mut(k, t) += sum / n2 as f32;
            },
        );
    });
    for c in 0..2 {
        still.touched_comfort[c].raise(&mut map.layers[c], Reduce::Mean);
    }
}
