//! maps: the world's per-texel buffers (colour, presence mask, comfort, density, push-out) and the
//! position hash, filled by tile-phase passes. See README.md for the contract.

pub mod color_map;
pub mod comfort;
pub mod cover;
pub mod density;
pub mod grid;
pub mod nutrition;
pub mod plugin;
pub mod position_hash;
pub mod shape;
pub mod statics;
pub mod tiles;
#[cfg(feature = "testkit")]
pub mod testkit;

pub use color_map::{color_map_fill_system, ColorLayer, ColorMap, ColourItem};
pub use comfort::{comfort_map_fill_system, ComfortMap, ComfortSource};
pub use cover::{cover_hit, TexelCover};
pub use density::{collision_of, CollisionLayer, CollisionMask, DensityMap, PushOutMap};
pub use nutrition::{nutrition_map_fill_system, Edible, NutritionMap};
pub use grid::{footprint, footprint_raw, side, LayerGrid, TexRect, WorldSize, MARGIN, TILE};
pub use plugin::{MapsMetrics, MapsPlugin, MapsSet};
pub use shape::{blob_depth, BlobShape};
pub use position_hash::{position_hash_system, HashEntry, LayerHash, PositionHash};
pub use statics::{
    base_version_changed, cover_changed, static_bake_system, static_colour_bake, statics_changed, MapStatic, StaticBase,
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
    pub use crate::shape::*;
    pub use crate::statics::*;
    pub use crate::tiles::*;
}
