//! Comfort: a signed value per collision group, on every level. Each source adds its value to the texels of its
//! footprint, and half of it to the ring around (as v0). Non-grass statics live in the baseline (StaticBase.comfort);
//! moving sources, and grass even when it carries MapStatic, are added every n ticks.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::IVec2;
use ln_core::{Lod, Transform2, WorldSize};
use lod::{LodState, LodTex, Reduce};

use crate::density::{collision_of, CollisionLayer};
use crate::plugin::MapsMetrics;
use crate::statics::{MapStatic, StaticBase};
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use crate::write::for_hi_texels;

/// Adds comfort around the entity. Clamped to -1..=1 by the constructor.
#[derive(Component, Clone, Copy, Debug)]
pub struct ComfortSource(pub f32);

impl ComfortSource {
    pub fn new(v: f32) -> Self {
        Self(if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 })
    }
}

/// Comfort per collision layer, on every level. Stored unclamped; read() clamps.
#[derive(Resource)]
pub struct ComfortMap {
    pub layers: [LodTex<f32>; 2],
}

impl ComfortMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
        }
    }

    /// The stored level-3 comfort of a cell, unclamped (the whole map with LOD off).
    pub fn level3(&self, cl: CollisionLayer, cell: IVec2) -> f32 {
        *self.layers[cl as usize].texel_ref(Lod::L3, cell)
    }

    /// Comfort at a cell, read at local level 3 (the cell's hi level when it is coarser). Clamped to -1..=1.
    pub fn read(&self, st: &LodState, cl: CollisionLayer, cell: IVec2) -> f32 {
        self.read_at(st, cl, Lod::L3, cell)
    }

    /// Comfort at a cell read at the wanted level, or the finest level that holds the cell when that is coarser.
    pub fn read_at(&self, st: &LodState, cl: CollisionLayer, want: Lod, cell: IVec2) -> f32 {
        self.layers[cl as usize]
            .sample(st, want, cell)
            .map_or(0.0, |(v, _)| v)
            .clamp(-1.0, 1.0)
    }
}

/// Adds one source to the comfort layers: the footprint gets the value, its 1-cell ring half of it. Each texel gets the
/// sum over its cells divided by the cells per texel, so a fully covered texel gets the value. A source on a grass
/// layer writes its group's collision map.
pub fn add_comfort(layers: &mut [LodTex<f32>; 2], st: &LodState, it: &BinItem<f32>, w: TileWriter, ws: WorldSize) {
    let g = collision_of(it.layer.group()) as usize;
    let v = it.p;
    let fp = it.fp;
    let region = it.fp_raw.expand(1).clip(ws);
    let tex = &mut layers[g];
    for_hi_texels(
        st,
        region,
        |c| {
            w.check(c.x, c.y);
            if fp.contains(c.x, c.y) { v } else { v * 0.5 }
        },
        |k, t, sum, n2| {
            *tex.texel_mut(k, t) += sum / n2 as f32;
        },
    );
}

/// Every n ticks (or when the statics baseline changes): copy the baseline, add the moving sources, downsample.
pub fn comfort_map_fill_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    base: Res<StaticBase>,
    mut map: ResMut<ComfortMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &ComfortSource, Option<&MapStatic>)>,
) {
    for c in 0..2 {
        map.layers[c].copy_from(&base.comfort[c]);
    }
    // A static on a non-grass layer is in the baseline already. A plant on a grass layer is always a moving source.
    bins.rebuild(
        *ws,
        1,
        q.iter()
            .filter(|(_, t, _, s)| s.is_none() || t.layer.is_grass())
            .map(|(e, t, s, _)| (e, t.layer, t.pos, t.size, s.0)),
    );
    m.oversize_comfort = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_comfort(&mut map.layers, &st, it, w, *ws));
    for c in 0..2 {
        map.layers[c].downsample(&st, Reduce::Mean);
    }
}
