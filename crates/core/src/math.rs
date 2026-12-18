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

/// Facing from a velocity: atan2(v.y, v.x) when |v| >= min_speed, else prev_rot. -pi is returned as pi.
pub fn rot_from_velocity(v: Vec2, prev_rot: f32, min_speed: f32) -> f32 {
    if v.length() < min_speed {
        return prev_rot;
    }
    let a = v.y.atan2(v.x);
    if a == -std::f32::consts::PI { std::f32::consts::PI } else { a }
}
