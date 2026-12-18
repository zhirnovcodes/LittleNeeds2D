//! World size and texel rectangles, shared by maps and lod.

use bevy_ecs::resource::Resource;

/// Tile side in texels.
pub const TILE: i32 = 16;

/// World size in texels. Both sides are non-zero multiples of 16 and at most 4096.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldSize {
    pub w: u32,
    pub h: u32,
}

impl WorldSize {
    /// 25.6 m x 16 m.
    pub const V0: Self = Self { w: 256, h: 160 };

    pub fn cells(self) -> usize {
        self.w as usize * self.h as usize
    }

    pub fn tiles_x(self) -> u32 {
        self.w / TILE as u32
    }

    pub fn tiles_y(self) -> u32 {
        self.h / TILE as u32
    }

    pub fn tiles(self) -> usize {
        (self.tiles_x() * self.tiles_y()) as usize
    }

    /// [0, w) x [0, h).
    pub fn rect(self) -> TexRect {
        TexRect {
            x0: 0,
            y0: 0,
            x1: self.w as i32,
            y1: self.h as i32,
        }
    }
}

/// Half-open rectangle [x0, x1) x [y0, y1), in i32 so a footprint can exist before clipping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TexRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl TexRect {
    pub fn w(self) -> i32 {
        self.x1 - self.x0
    }

    pub fn h(self) -> i32 {
        self.y1 - self.y0
    }

    pub fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// Intersect with the world. May become empty.
    pub fn clip(self, ws: WorldSize) -> Self {
        TexRect {
            x0: self.x0.max(0),
            y0: self.y0.max(0),
            x1: self.x1.min(ws.w as i32),
            y1: self.y1.min(ws.h as i32),
        }
    }

    /// Grow by r on every side.
    pub fn expand(self, r: i32) -> Self {
        TexRect {
            x0: self.x0 - r,
            y0: self.y0 - r,
            x1: self.x1 + r,
            y1: self.y1 + r,
        }
    }

    pub fn intersects(self, o: Self) -> bool {
        !self.is_empty() && !o.is_empty() && self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    /// An empty rectangle is contained in anything.
    pub fn contains_rect(self, o: Self) -> bool {
        o.is_empty() || (self.x0 <= o.x0 && o.x1 <= self.x1 && self.y0 <= o.y0 && o.y1 <= self.y1)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        self.x0 <= x && x < self.x1 && self.y0 <= y && y < self.y1
    }

    /// Row-major.
    pub fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        (self.y0..self.y1).flat_map(move |y| (self.x0..self.x1).map(move |x| (x, y)))
    }
}
