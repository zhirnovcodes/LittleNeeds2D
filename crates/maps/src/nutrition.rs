use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::Transform2;

use crate::density::{collision_of, CollisionLayer};
use crate::grid::{LayerGrid, WorldSize};
use crate::plugin::MapsMetrics;
use crate::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};

/// Food in the world: algae, corpses, poop. The nutrition is shared over the footprint.
#[derive(Component, Clone, Copy, Debug)]
pub struct Edible {
    pub nutrition: f32,
}

/// Summed nutrition per collision layer, one f32 per texel. Rebuilt every tick; the sum over the
/// map is the food in the world.
#[derive(Resource)]
pub struct NutritionMap {
    pub layers: [LayerGrid<f32>; 2],
}

impl NutritionMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
        }
    }

    /// Nutrition on one texel of one collision layer (0 or more).
    pub fn read(&self, cl: CollisionLayer, x: u32, y: u32) -> f32 {
        self.layers[cl as usize].get(x, y)
    }
}

/// Adds one food item to its group's layer: each texel of its footprint gets nutrition / footprint texels.
/// A food on a grass layer writes its group's collision map (LowerGrass to Ground, HigherGrass to Crowd).
pub fn add_nutrition(layers: &mut [LayerGrid<f32>; 2], it: &BinItem<f32>, w: TileWriter) {
    let texels = it.fp.w() * it.fp.h();
    if texels <= 0 {
        return;
    }
    let nutrition = if it.p.is_finite() { it.p.max(0.0) } else { 0.0 };
    let share = nutrition / texels as f32;
    let g = &mut layers[collision_of(it.layer.group()) as usize];
    for (x, y) in it.fp.cells() {
        w.check(x, y);
        let i = g.idx(x as u32, y as u32);
        *g.at_mut(i) += share;
    }
}

/// Every tick: clear, then add every Edible. Runs in MapsSet::Nutrition, after Comfort.
pub fn nutrition_map_fill_system(
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    mut map: ResMut<NutritionMap>,
    mut bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2, &Edible)>,
) {
    for g in map.layers.iter_mut() {
        g.clear();
    }
    bins.rebuild(*ws, 0, q.iter().map(|(e, t, ed)| (e, t.layer, t.pos, t.size, ed.nutrition)));
    m.oversize_nutrition = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_nutrition(&mut map.layers, it, w));
}
