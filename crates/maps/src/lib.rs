//! maps: the world's per-texel buffers on the LOD windows (colour presence on two layers, 1-bit rock map, comfort,
//! nutrition, density and push-out), the static index and raster, and the position hash. Filled by tile-phase passes.
//! See Documents/crates/maps-v0.1.0.html for the spec.

pub mod color_map;
pub mod comfort;
pub mod cover;
pub mod density;
pub mod grid;
pub mod nutrition;
pub mod plugin;
pub mod position_hash;
pub mod presence;
pub mod raster;
pub mod rocks;
pub mod shape;
pub mod statics;
pub mod tiles;
pub mod write;
#[cfg(feature = "testkit")]
pub mod testkit;

pub use color_map::{
    color_add_system, color_downsample_system, grass_on, grass_pass_system, rock_on, rock_pass_system, ColorMap, ColourHide,
    ColourItem, ColourPasses, GrassHide,
};
pub use comfort::{comfort_map_fill_system, ComfortMap, ComfortSource};
pub use cover::{cover_hit, TexelCover};
pub use density::{collision_of, CollisionLayer, CollisionMask, DensityMap, PushOutMap};
pub use grid::{footprint, footprint_raw, side, LayerGrid, TexRect, WorldSize, MARGIN, TILE};
pub use nutrition::{nutrition_map_fill_system, Edible, NutritionMap};
pub use plugin::{maps_ensure_system, MapBytes, MapsMetrics, MapsPlugin, MapsSet};
pub use position_hash::{position_hash_system, HashEntry, LayerHash, PositionHash};
pub use presence::Presence32;
pub use rocks::{perlin2, rock_bits_system, rock_bucket, RockBits, RockColour};
pub use shape::{blob_depth, BlobShape};
pub use statics::{
    base_version_changed, statics_changed, static_index_system, static_raster_system, MapStatic, RasterJobs, StaticBase,
    StaticEntry, StaticIndex,
};
pub use tiles::{run_fill, FillMode, TileBins, TileId, TileWriter};

pub mod prelude {
    pub use crate::color_map::*;
    pub use crate::comfort::*;
    pub use crate::cover::*;
    pub use crate::density::*;
    pub use crate::grid::*;
    pub use crate::nutrition::*;
    pub use crate::plugin::*;
    pub use crate::position_hash::*;
    pub use crate::presence::*;
    pub use crate::rocks::*;
    pub use crate::shape::*;
    pub use crate::statics::*;
    pub use crate::tiles::*;
}
