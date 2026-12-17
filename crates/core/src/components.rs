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

/// Draw order within one layer: higher draws on top. Renderers only; the simulation never reads it.
pub mod draw_order {
    /// Poop: under everything else on its layer.
    pub const POOP: u8 = 32;
    /// Corpses: above poop, under living creatures.
    pub const CORPSE: u8 = 64;
    /// The default of Render::new: creatures, grass and the rest.
    pub const DEFAULT: u8 = 128;
}

/// Display colour and draw order. The bucket is computed in the constructor, so it is never stale (D6).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Render {
    color: Rgba8,
    bucket: u8, // always matches color
    /// Draw order within the layer (see draw_order); higher draws on top.
    order: u8,
}

impl Render {
    /// Draw order draw_order::DEFAULT.
    pub const fn new(color: Rgba8) -> Self {
        Self {
            color,
            bucket: bucket_of(color),
            order: draw_order::DEFAULT,
        }
    }

    /// The same colour with another draw order.
    pub const fn with_order(self, order: u8) -> Self {
        Self { order, ..self }
    }

    pub const fn order(&self) -> u8 {
        self.order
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

    /// Keeps the draw order.
    pub fn set_color(&mut self, c: Rgba8) {
        *self = Self::new(c).with_order(self.order);
    }
}
