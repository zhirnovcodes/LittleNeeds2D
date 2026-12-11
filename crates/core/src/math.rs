pub use bevy_math::{IVec2, Vec2};

pub const TEXELS_PER_METRE: f32 = 10.0;
pub const TEXELS_PER_METRE_I: i32 = 10;

/// Texel containing a position: floor(pos * 10). x grows right, y grows DOWN (row 0 is the top, like canvas and textures).
/// Negative positions floor downward (-0.05 m -> -1).
pub fn to_texel(pos: Vec2) -> IVec2 {
    (pos * TEXELS_PER_METRE).floor().as_ivec2()
}

/// Centre of a texel, in metres.
pub fn texel_centre(t: IVec2) -> Vec2 {
    (t.as_vec2() + Vec2::splat(0.5)) / TEXELS_PER_METRE
}

/// Side of the square footprint in texels: ceil(size), at least 1. 1.7 -> 2, 0.25 -> 1, 2.0 -> 2, 4.5 -> 5, NaN -> 1.
pub fn footprint_side(size: f32) -> u32 {
    (size.ceil() as u32).max(1)
}
