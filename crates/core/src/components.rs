use bevy_ecs::component::Component;
use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::color::{bucket_of, ColorMask, Rgba8};
use crate::layer::Layer;

/// The layer lives only here (D6).
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform2 {
    /// Metres.
    pub pos: Vec2,
    /// Texels. Footprint side = footprint_side(size).
    pub size: f32,
    pub layer: Layer,
}

/// Display colour. The bucket is computed in the constructor, so it is never stale (D6).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Render {
    color: Rgba8,
    bucket: u8, // always matches color
}

impl Render {
    pub const fn new(color: Rgba8) -> Self {
        Self {
            color,
            bucket: bucket_of(color),
        }
    }

    pub const fn color(&self) -> Rgba8 {
        self.color
    }

    pub const fn bucket(&self) -> u8 {
        self.bucket
    }

    pub const fn mask(&self) -> ColorMask {
        ColorMask::from_bucket(self.bucket)
    }

    pub fn set_color(&mut self, c: Rgba8) {
        *self = Self::new(c);
    }
}
