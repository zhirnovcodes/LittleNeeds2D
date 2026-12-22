//! MapsPlugin: allocates every map on the LOD windows, runs the bake, hash, colour, comfort and nutrition passes.

use bevy_app::{App, FixedUpdate, Plugin, Startup};
use bevy_ecs::prelude::{Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemCondition, SystemSet};
use ln_core::{every_speed_ticks, every_ticks, TickSet, Transform2, WorldSize};
use lod::{lod_init_system, LodPlugin, LodSettings, LodState, LodTex, LodValue};

use crate::color_map::{color_fill_system, ColorMap, ColourPasses, GrassHide};
use crate::comfort::{comfort_map_fill_system, ComfortMap, ComfortSource};
use crate::density::{DensityMap, PushOutMap};
use crate::nutrition::{nutrition_map_fill_system, Edible, NutritionMap};
use crate::position_hash::{position_hash_system, PositionHash};
use crate::presence::Presence32;
use crate::rocks::{rock_bits_system, RockBits, RockColour};
use crate::statics::{static_index_system, static_raster_system, MapStatic, RasterJobs, StaticBase, StaticIndex};
use crate::still::{
    on_static_removed, on_still_removed, still_index_system, still_look_changed, still_todo_system, StillIndex, StillMaps,
};
use crate::tiles::FillMode;

/// Size, comfort cadence, LOD settings. Default: 256 x 160 texels, comfort every 15 ticks (0.5 sim s), offset 0, LOD
/// off (level 3 is the whole map, the v0 layout), 8 static slots per texel, grass hide 0.7, rocks in every grey.
pub struct MapsPlugin {
    pub size: WorldSize,
    pub comfort_every: u32,
    pub comfort_offset: u32,
    pub lod: LodSettings,
    pub static_slots: u8,
    pub grass_hide: f32,
    pub rock_colour: RockColour,
}

impl Default for MapsPlugin {
    fn default() -> Self {
        Self {
            size: WorldSize::V0,
            comfort_every: 15,
            comfort_offset: 0,
            lod: LodSettings::default(),
            static_slots: 8,
            grass_hide: 0.7,
            rock_colour: RockColour::default(),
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

/// Bytes per level (index = level 0..=3) of each map, summed over its layers. Set by maps_ensure_system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapBytes {
    pub colour: [usize; 4],
    pub comfort: [usize; 4],
    pub comfort_base: [usize; 4],
    pub nutrition: [usize; 4],
    pub density: [usize; 4],
    pub push_out: [usize; 4],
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
    /// Static raster chunks (64 x 64 cells) painted in the last ticks, summed.
    pub raster_chunks: u64,
    /// Statics that did not fit their texel's inline slots (kept in the overflow list).
    pub static_overflow: u32,
    /// Colour texels written by grass in the last tick (only in chunks where the grass changed).
    pub grass_texels: u64,
    /// Cells with rock (both layers), set when the rock bits are redone.
    pub rock_cells: u64,
    /// Bytes of the two rock bit maps (whole map, not per level).
    pub rock_bytes: usize,
    pub bytes: MapBytes,
    /// Wall ms the colour map passes took since the host last zeroed this (the host adds it up every tick and sets it
    /// back to 0). A tick that skips the colour pass adds nothing.
    pub color_ms: f64,
}

/// Start of the colour pass in the current tick.
#[derive(Resource, Default)]
struct ColorClock(Option<bevy_platform::time::Instant>);

fn color_clock_start(mut c: ResMut<ColorClock>) {
    c.0 = Some(bevy_platform::time::Instant::now());
}

fn color_clock_end(mut c: ResMut<ColorClock>, mut m: ResMut<MapsMetrics>) {
    if let Some(t0) = c.0.take() {
        m.color_ms += t0.elapsed().as_secs_f64() * 1000.0;
    }
}

fn add4(a: [usize; 4], b: [usize; 4]) -> [usize; 4] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// Reallocates a texture (filled with clear) when its level sides no longer match the state. True if it did.
fn fit<T: LodValue>(t: &mut LodTex<T>, st: &LodState, clear: T) -> bool {
    if t.fits(st) {
        return false;
    }
    *t = LodTex::new_upto(st, clear, t.top());
    true
}

/// Startup (after lod_init_system) and first in MapsSet::Bake: makes every texture match the LOD state. Sizes change
/// only with the settings or the world, so this allocates once in practice. A reallocation bumps StaticBase.version,
/// which redoes the static rasters.
pub fn maps_ensure_system(
    st: Res<LodState>,
    mut colour: ResMut<ColorMap>,
    mut base: ResMut<StaticBase>,
    mut comfort: ResMut<ComfortMap>,
    mut nutrition: ResMut<NutritionMap>,
    mut density: ResMut<DensityMap>,
    mut push: ResMut<PushOutMap>,
    rocks: Res<RockBits>,
    mut m: ResMut<MapsMetrics>,
) {
    let mut changed = false;
    for l in colour.layers.iter_mut() {
        changed |= fit(l, &st, Presence32::default());
    }
    let b = &mut *base;
    for c in b.comfort.iter_mut() {
        changed |= fit(c, &st, 0.0);
    }
    for d in b.density.iter_mut() {
        changed |= fit(d, &st, 0.0);
    }
    for c in comfort.layers.iter_mut() {
        changed |= fit(c, &st, 0.0);
    }
    for n in nutrition.layers.iter_mut() {
        changed |= fit(n, &st, 0.0);
    }
    for d in density.layers.iter_mut() {
        changed |= fit(d, &st, 0.0);
    }
    for p in push.layers.iter_mut() {
        changed |= fit(p, &st, [0.0; 3]);
    }
    if changed {
        base.version += 1;
    }

    let mut bytes = MapBytes::default();
    for l in colour.layers.iter() {
        bytes.colour = add4(bytes.colour, l.bytes());
    }
    for c in base.comfort.iter() {
        bytes.comfort_base = add4(bytes.comfort_base, c.bytes());
    }
    for c in comfort.layers.iter() {
        bytes.comfort = add4(bytes.comfort, c.bytes());
    }
    for n in nutrition.layers.iter() {
        bytes.nutrition = add4(bytes.nutrition, n.bytes());
    }
    for d in density.layers.iter() {
        bytes.density = add4(bytes.density, d.bytes());
    }
    for p in push.layers.iter() {
        bytes.push_out = add4(bytes.push_out, p.bytes());
    }
    m.bytes = bytes;
    m.rock_bytes = rocks.bytes();
}

impl Plugin for MapsPlugin {
    fn build(&self, app: &mut App) {
        let ws = self.size;
        assert!(
            ws.w > 0 && ws.h > 0 && ws.w % 16 == 0 && ws.h % 16 == 0 && ws.w <= 4096 && ws.h <= 4096,
            "world size must be non-zero multiples of 16, at most 4096: {ws:?}"
        );
        app.insert_resource(ws);
        if !app.is_plugin_added::<LodPlugin>() {
            app.add_plugins(LodPlugin { settings: self.lod.clone() });
        }
        // The textures are empty until maps_ensure_system sizes them from the LOD state at Startup.
        let st = LodState::default();
        app.insert_resource(ColorMap::new(&st))
            .insert_resource(DensityMap::new(&st))
            .insert_resource(PushOutMap::new(&st))
            .insert_resource(ComfortMap::new(&st))
            .insert_resource(NutritionMap::new(&st))
            .insert_resource(PositionHash::new(ws))
            .insert_resource(StaticBase::new(&st))
            .insert_resource(StaticIndex::new(ws, self.static_slots))
            .insert_resource(StillIndex::new(ws, st.chunk))
            .insert_resource(StillMaps::new(&st))
            .insert_resource(GrassHide(self.grass_hide))
            .insert_resource(RockBits::new(ws))
            .insert_resource(self.rock_colour)
            .init_resource::<FillMode>()
            .init_resource::<RasterJobs>()
            .init_resource::<ColourPasses>()
            .init_resource::<MapsMetrics>()
            .init_resource::<ColorClock>()
            .configure_sets(FixedUpdate, (MapsSet::Bake, MapsSet::Hash).chain().in_set(TickSet::Physics))
            .configure_sets(FixedUpdate, (MapsSet::Color, MapsSet::Comfort, MapsSet::Nutrition).chain().in_set(TickSet::Behaviour))
            .add_observer(on_static_removed)
            .add_observer(on_still_removed::<Transform2>)
            .add_observer(on_still_removed::<MapStatic>)
            .add_observer(on_still_removed::<Edible>)
            .add_observer(on_still_removed::<ComfortSource>)
            .add_systems(Startup, maps_ensure_system.after(lod_init_system))
            .add_systems(
                FixedUpdate,
                (
                    maps_ensure_system.in_set(MapsSet::Bake),
                    static_index_system
                        .in_set(MapsSet::Bake)
                        .after(maps_ensure_system),
                    rock_bits_system.in_set(MapsSet::Bake).after(static_index_system),
                    static_raster_system.in_set(MapsSet::Bake).after(rock_bits_system),
                    position_hash_system.in_set(MapsSet::Hash),
                    // At x2 and above the still maps, the colour, comfort and food are redone every `speed` ticks; the
                    // changed chunks pile up in the still index meanwhile.
                    (still_index_system, still_todo_system.run_if(every_speed_ticks(1.0)))
                        .chain()
                        .in_set(MapsSet::Bake)
                        .after(static_raster_system),
                    color_clock_start.in_set(MapsSet::Color).run_if(every_speed_ticks(1.0)).before(color_fill_system),
                    color_fill_system.in_set(MapsSet::Color).run_if(every_speed_ticks(1.0)),
                    color_clock_end.in_set(MapsSet::Color).run_if(every_speed_ticks(1.0)).after(color_fill_system),
                    comfort_map_fill_system.in_set(MapsSet::Comfort).run_if(every_speed_ticks(1.0)).run_if(
                        every_ticks(self.comfort_every as u64, self.comfort_offset as u64).or_eager(still_look_changed),
                    ),
                    nutrition_map_fill_system.in_set(MapsSet::Nutrition).run_if(every_speed_ticks(1.0)),
                ),
            );
    }
}
