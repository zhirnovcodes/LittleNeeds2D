use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::{Transform2};

use crate::density::{collision_of, CollisionLayer};
use crate::grid::{LayerGrid, WorldSize};
use crate::plugin::MapsMetrics;
use crate::statics::{MapStatic, StaticBase};
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};

/// Adds comfort around the entity. Clamped to -1..=1 by the constructor.
#[derive(Component, Clone, Copy, Debug)]
pub struct ComfortSource(pub f32);

impl ComfortSource {
    pub fn new(v: f32) -> Self {
        Self(if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 })
    }
}

/// Raw comfort sums per collision layer. Stored unclamped; read() clamps.
#[derive(Resource)]
pub struct ComfortMap {
    pub layers: [LayerGrid<f32>; 2],
}

impl ComfortMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
        }
    }

    /// Clamped to -1..=1.
    pub fn read(&self, cl: CollisionLayer, x: u32, y: u32) -> f32 {
        self.layers[cl as usize].get(x, y).clamp(-1.0, 1.0)
    }
}

/// Adds one source to the comfort layers: the footprint gets the value, its 1-texel ring gets half.
/// A source on a grass layer writes its group's collision map (LowerGrass to Ground, HigherGrass to Crowd).
pub fn add_comfort(layers: &mut [LayerGrid<f32>; 2], it: &BinItem<f32>, w: TileWriter, ws: WorldSize) {
    let g = &mut layers[collision_of(it.layer.group()) as usize];
    let v = it.p;
    let half = v * 0.5;
    for (x, y) in it.fp_raw.expand(1).clip(ws).cells() {
        w.check(x, y); // footprint plus the ring, diagonals included
        let i = g.idx(x as u32, y as u32);
        *g.at_mut(i) += if it.fp.contains(x, y) { v } else { half };
    }
}

/// Every n ticks (or when the statics baseline changes): copy the baseline, then add the moving sources.
pub fn comfort_map_fill_system(
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    base: Res<StaticBase>,
    mut map: ResMut<ComfortMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &ComfortSource), Without<MapStatic>>,
) {
    for c in 0..2 {
        map.layers[c].copy_from(&base.comfort[c]);
    }
    bins.rebuild(*ws, 1, q.iter().map(|(e, t, s)| (e, t.layer, t.pos, t.size, s.0)));
    m.oversize_comfort = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_comfort(&mut map.layers, it, w, *ws));
}
