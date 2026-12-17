use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemCondition, SystemSet};
use ln_core::{every_ticks, TickSet};

use crate::color_map::{color_map_fill_system, ColorMap};
use crate::comfort::{comfort_map_fill_system, ComfortMap};
use crate::density::{DensityMap, PushOutMap};
use crate::grid::WorldSize;
use crate::nutrition::{nutrition_map_fill_system, NutritionMap};
use crate::position_hash::{position_hash_system, PositionHash};
use crate::statics::{
    base_version_changed, cover_changed, static_bake_system, static_colour_bake, statics_changed, StaticBase,
};
use crate::tiles::FillMode;

/// Size, comfort cadence. Default: 256 x 160 texels, comfort every 15 ticks (0.5 sim s), offset 0.
pub struct MapsPlugin {
    pub size: WorldSize,
    pub comfort_every: u32,
    pub comfort_offset: u32,
}

impl Default for MapsPlugin {
    fn default() -> Self {
        Self {
            size: WorldSize::V0,
            comfort_every: 15,
            comfort_offset: 0,
        }
    }
}

/// Bake and Hash run in TickSet::Physics; Color and Comfort in TickSet::Behaviour.
#[derive(SystemSet, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MapsSet {
    Bake,
    Hash,
    Color,
    Comfort,
    Nutrition,
}

/// Counts for hosts and examples. Nothing in the simulation reads it.
#[derive(Resource, Default, Debug, Clone)]
pub struct MapsMetrics {
    pub hashed: [u32; 2],
    pub oversize_color: u32,
    pub oversize_comfort: u32,
    pub oversize_nutrition: u32,
    pub statics: u32,
    pub bakes: u64,
}

impl Plugin for MapsPlugin {
    fn build(&self, app: &mut App) {
        let ws = self.size;
        assert!(
            ws.w > 0 && ws.h > 0 && ws.w % 16 == 0 && ws.h % 16 == 0 && ws.w <= 4096 && ws.h <= 4096,
            "world size must be non-zero multiples of 16, at most 4096: {ws:?}"
        );
        app.insert_resource(ws)
            .insert_resource(ColorMap::new(ws))
            .insert_resource(DensityMap::new(ws))
            .insert_resource(PushOutMap::new(ws))
            .insert_resource(ComfortMap::new(ws))
            .insert_resource(NutritionMap::new(ws))
            .insert_resource(PositionHash::new(ws))
            .insert_resource(StaticBase::new(ws))
            .init_resource::<FillMode>()
            .init_resource::<MapsMetrics>()
            .configure_sets(FixedUpdate, (MapsSet::Bake, MapsSet::Hash).chain().in_set(TickSet::Physics))
            .configure_sets(FixedUpdate, (MapsSet::Color, MapsSet::Comfort, MapsSet::Nutrition).chain().in_set(TickSet::Behaviour))
            .add_systems(
                FixedUpdate,
                (
                    static_bake_system.in_set(MapsSet::Bake).run_if(statics_changed),
                    static_colour_bake
                        .in_set(MapsSet::Bake)
                        .after(static_bake_system)
                        .run_if(cover_changed),
                    position_hash_system.in_set(MapsSet::Hash),
                    color_map_fill_system.in_set(MapsSet::Color),
                    comfort_map_fill_system.in_set(MapsSet::Comfort).run_if(
                        // or_eager evaluates both, so base_version_changed sees every tick.
                        every_ticks(self.comfort_every as u64, self.comfort_offset as u64)
                            .or_eager(base_version_changed),
                    ),
                    nutrition_map_fill_system.in_set(MapsSet::Nutrition),
                ),
            );
    }
}
