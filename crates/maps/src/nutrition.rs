//! Nutrition (food) per collision group, on every level. An item's nutrition is shared over its footprint cells, and
//! each level sums its children, so a level-0 texel holds the food of its 64 cells.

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
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use crate::write::for_hi_texels;

/// Food in the world: algae, corpses, poop. The nutrition is shared over the footprint.
#[derive(Component, Clone, Copy, Debug)]
pub struct Edible {
    pub nutrition: f32,
}

/// Summed nutrition per collision layer, on every level. Rebuilt every tick.
#[derive(Resource)]
pub struct NutritionMap {
    pub layers: [LodTex<f32>; 2],
}

impl NutritionMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            layers: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
        }
    }

    /// The stored level-3 nutrition of a cell, unclamped (the whole map with LOD off).
    pub fn level3(&self, cl: CollisionLayer, cell: IVec2) -> f32 {
        *self.layers[cl as usize].texel_ref(Lod::L3, cell)
    }

    /// Nutrition at a cell, read at local level 3 (the cell's hi level when it is coarser). Zero outside the world.
    pub fn read(&self, st: &LodState, cl: CollisionLayer, cell: IVec2) -> f32 {
        self.layers[cl as usize].sample(st, Lod::L3, cell).map_or(0.0, |(v, _)| v)
    }
}

/// Adds one food item to its group's layer: each cell of its footprint gives nutrition / footprint cells.
pub fn add_nutrition(layers: &mut [LodTex<f32>; 2], st: &LodState, it: &BinItem<f32>, w: TileWriter) {
    let cells = it.fp.w() * it.fp.h();
    if cells <= 0 {
        return;
    }
    let nutrition = if it.p.is_finite() { it.p.max(0.0) } else { 0.0 };
    let share = nutrition / cells as f32;
    let tex = &mut layers[collision_of(it.layer.group()) as usize];
    for_hi_texels(
        st,
        it.fp,
        |c| {
            w.check(c.x, c.y);
            1.0
        },
        |k, t, sum, _| {
            *tex.texel_mut(k, t) += share * sum;
        },
    );
}

/// Every tick: clear, add every Edible at its hi level, then sum down the levels.
pub fn nutrition_map_fill_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    mut map: ResMut<NutritionMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Edible)>,
) {
    for g in map.layers.iter_mut() {
        for k in Lod::ALL {
            g.clear_level(k);
        }
    }
    bins.rebuild(*ws, 0, q.iter().map(|(e, t, ed)| (e, t.layer, t.pos, t.size, ed.nutrition)));
    m.oversize_nutrition = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_nutrition(&mut map.layers, &st, it, w));
    for g in map.layers.iter_mut() {
        g.downsample(&st, Reduce::Sum);
    }
}

