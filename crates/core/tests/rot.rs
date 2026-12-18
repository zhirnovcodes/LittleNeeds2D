//! C9–C10: facing from velocity, and old Transform2 data without rot.

use std::f32::consts::PI;

use ln_core::{rot_from_velocity, Layer, Transform2, Vec2};

/// C9: atan2 above the minimum speed, previous facing below it, -pi reported as pi.
#[test]
fn c9_rot_from_velocity() {
    assert_eq!(rot_from_velocity(Vec2::new(3.0, 4.0), 0.0, 0.05), 4f32.atan2(3.0));
    assert_eq!(rot_from_velocity(Vec2::new(0.01, 0.0), 1.0, 0.05), 1.0);
    assert_eq!(rot_from_velocity(Vec2::new(-1.0, -0.0), 0.0, 0.05), PI);
}

/// C10: a v0 Transform2 without the rot key deserialises with rot = 0.
#[test]
fn c10_transform_without_rot_reads_as_zero() {
    let t = Transform2 {
        pos: Vec2::new(1.5, -2.0),
        size: 3.0,
        layer: Layer::Crowd,
        rot: 0.5,
    };
    let mut value = serde_json::to_value(t).unwrap();
    value.as_object_mut().unwrap().remove("rot");
    let back: Transform2 = serde_json::from_value(value).unwrap();
    assert_eq!(back.rot, 0.0);
    assert_eq!(back.pos, t.pos);
    assert_eq!(back.size, t.size);
    assert_eq!(back.layer, t.layer);
}
