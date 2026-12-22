//! Nutrition (food) per collision group, on every level. An item's nutrition is shared over its footprint cells, and
//! each level sums its children, so a level-0 texel holds the food of its 64 cells.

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
use crate::statics::MapStatic;
use crate::still::{cut, finish_chunk, for_texels, texels_of, StillIndex, StillMaps, FOOD};
use crate::tiles::{run_fill, FillMode, TileBins};
use crate::write::for_hi_texels;

/// Food in the world: algae, corpses, poop. The nutrition is shared over the footprint.
#[derive(Component, Clone, Copy, Debug)]
pub struct Edible {
    pub nutrition: f32,
}

/// Summed nutrition per collision layer, on every level. Up to date after every tick.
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

    /// The stored level-3 nutrition of a cell, unclamped (the whole map at level 3 when zone A covers it).
    pub fn level3(&self, cl: CollisionLayer, cell: IVec2) -> f32 {
        *self.layers[cl as usize].texel_ref(Lod::L3, cell)
    }

    /// Nutrition at a cell, read at local level 3 (the cell's hi level when it is coarser). Zero outside the world.
    pub fn read(&self, st: &LodState, cl: CollisionLayer, cell: IVec2) -> f32 {
        self.layers[cl as usize].sample(st, Lod::L3, cell).map_or(0.0, |(v, _)| v)
    }
}

/// An item's food per cell of its footprint.
fn share_of(nutrition: f32, fp: TexRect) -> f32 {
    let n = if nutrition.is_finite() { nutrition.max(0.0) } else { 0.0 };
    n / (fp.w() * fp.h()).max(1) as f32
}

/// Every tick: takes last tick's moving food off the map, redoes the chunks whose still food changed (plants that grew,
/// were eaten or died), and adds the food that is not still (corpses, poop). Coarser levels sum their finer ones.
#[allow(clippy::too_many_arguments)]
pub fn nutrition_map_fill_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    index: Res<StillIndex>,
    mut still: ResMut<StillMaps>,
    mut map: ResMut<NutritionMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Edible), Without<MapStatic>>,
) {
    let (still, map, st) = (&mut *still, &mut *map, &*st);
    for g in 0..2 {
        still.touched_food[g].undo(&mut map.layers[g], &still.food[g]);
    }
    for &(c, _) in still.todo.iter().filter(|(_, what)| what & FOOD != 0) {
        let rect = index.rect(c);
        let k = st.hi_at(IVec2::new(rect.x0, rect.y0));
        for g in 0..2 {
            let tex = &mut still.food[g];
            for (x, y) in texels_of(k, rect).cells() {
                *tex.texel_mut(k, IVec2::new(x, y)) = 0.0;
            }
            for e in index.touching(c).filter(|e| e.food > 0.0 && collision_of(e.layer.group()) as usize == g) {
                let share = share_of(e.food, e.fp);
                for_texels(k, cut(e.fp, rect), |_, _| 1.0, |t, cells| *tex.texel_mut(k, t) += share * cells);
            }
            finish_chunk(tex, &mut map.layers[g], rect, k, Reduce::Sum);
        }
    }

    let loose = q.iter().filter(|(_, t, _)| !t.layer.is_grass());
    bins.rebuild(*ws, 0, loose.map(|(e, t, ed)| (e, t.layer, t.pos, t.size, ed.nutrition)));
    m.oversize_nutrition = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| {
        let g = collision_of(it.layer.group()) as usize;
        let (tex, touched) = (&mut map.layers[g], &mut still.touched_food[g]);
        let share = share_of(it.p, it.fp);
        for_hi_texels(
            st,
            it.fp,
            |c| {
                w.check(c.x, c.y);
                1.0
            },
            |k, t, sum, _| {
                touched.mark(tex, k, t);
                *tex.texel_mut(k, t) += share * sum;
            },
        );
    });
    for g in 0..2 {
        still.touched_food[g].raise(&mut map.layers[g], Reduce::Sum);
    }
}
