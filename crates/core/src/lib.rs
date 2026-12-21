//! core (package `ln_core`): units, layers, colour buckets, shared ids, need curves,
//! Bevy-clock helpers and the fast RNG. See README.md for the contract.

pub mod color;
pub mod components;
pub mod curve;
pub mod grid;
pub mod ids;
pub mod layer;
pub mod lod;
pub mod math;
pub mod plugin;
pub mod rng;
pub mod time;

pub use color::{
    bucket_of, bucket_parts, column_hues, hue_of, value_of, ColorMask, ColorRange, ColorRangeError,
    HueSpan, Rgba8, GREY_COLUMN, HUE_STEPS, MIN_COLOUR_VALUE,
};
pub use components::{draw_order, Render, Transform2};
pub use grid::{TexRect, WorldSize, TILE};
pub use lod::Lod;
pub use curve::{Curve, CurveError, MAX_CURVE_POINTS};
pub use ids::{ActionId, Decision, LongVisionResult, VisionHit, VisionResult, MAX_VISION_TARGETS};
pub use layer::{Layer, LayerGroup};
pub use math::{footprint_side, rot_from_velocity, texel_centre, to_texel, IVec2, Vec2, TEXELS_PER_METRE, TEXELS_PER_METRE_I};
pub use plugin::CorePlugin;
pub use rng::{ChancePerSec, RngSeeder, SimRng};
pub use time::{
    apply_controls, count_tick, clock_speed, every_speed_ticks, every_ticks, last_tick_of_frame, speed_every, SpeedCadence, in_slice, measure_speed, secs_to_ticks, FrameTicks,
    SimControl, SimSpeed, SimStats, SimTick, TickSet, DT, MAX_TICKS_PER_FRAME, TICK_HZ,
};

pub mod prelude {
    pub use crate::color::*;
    pub use crate::components::*;
    pub use crate::curve::*;
    pub use crate::grid::*;
    pub use crate::ids::*;
    pub use crate::layer::*;
    pub use crate::lod::*;
    pub use crate::math::*;
    pub use crate::plugin::*;
    pub use crate::rng::*;
    pub use crate::time::*;
}
