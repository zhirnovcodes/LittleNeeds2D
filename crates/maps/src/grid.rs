use bevy_ecs::resource::Resource;
use ln_core::{to_texel, IVec2, Vec2};

/// Tile side in texels.
pub const TILE: i32 = 16;
/// Max spill past the owner tile, = TILE / 2 (see tiles.rs).
pub const MARGIN: i32 = 8;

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

/// Row-major grid of one value per texel: i = y * w + x, row 0 first.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerGrid<T> {
    w: u32,
    h: u32,
    data: Vec<T>,
}

impl<T: Copy> LayerGrid<T> {
    pub fn new(ws: WorldSize, v: T) -> Self {
        Self {
            w: ws.w,
            h: ws.h,
            data: vec![v; ws.cells()],
        }
    }

    pub fn w(&self) -> u32 {
        self.w
    }

    pub fn h(&self) -> u32 {
        self.h
    }

    #[inline]
    pub fn idx(&self, x: u32, y: u32) -> usize {
        debug_assert!(x < self.w && y < self.h);
        (y * self.w + x) as usize
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> T {
        self.data[self.idx(x, y)]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, v: T) {
        let i = self.idx(x, y);
        self.data[i] = v;
    }

    #[inline]
    pub fn at_mut(&mut self, i: usize) -> &mut T {
        &mut self.data[i]
    }

    pub fn fill(&mut self, v: T) {
        self.data.fill(v);
    }

    /// Same size as src; one memcpy.
    pub fn copy_from(&mut self, src: &Self) {
        assert_eq!((self.w, self.h), (src.w, src.h), "grid sizes differ");
        self.data.copy_from_slice(&src.data);
    }

    /// One slice per row.
    pub fn rows(&self) -> std::slice::ChunksExact<'_, T> {
        self.data.chunks_exact(self.w as usize)
    }

    pub fn as_slice(&self) -> &[T] {
        &self.data
    }
}

impl<T: Copy + Default> LayerGrid<T> {
    pub fn clear(&mut self) {
        self.fill(T::default());
    }
}

/// Footprint side in texels: n = max(1, ceil(size)), capped at 4096. NaN, 0 and negatives give 1.
pub fn side(size: f32) -> i32 {
    if size.is_finite() && size > 1.0 {
        (size.ceil() as i32).min(4096)
    } else {
        1
    }
}

/// Centre texel of a position, unclamped.
pub fn centre_texel(pos: Vec2) -> IVec2 {
    to_texel(pos)
}

/// Clamp a texel into the world.
pub fn clamp_to_world(c: IVec2, ws: WorldSize) -> IVec2 {
    IVec2::new(c.x.clamp(0, ws.w as i32 - 1), c.y.clamp(0, ws.h as i32 - 1))
}

/// Square of side(size) centred on c: start = c - (n - 1) / 2. Unclipped.
pub fn footprint_from_centre(c: IVec2, size: f32) -> TexRect {
    let n = side(size);
    let s = c - IVec2::splat((n - 1) / 2);
    TexRect {
        x0: s.x,
        y0: s.y,
        x1: s.x + n,
        y1: s.y + n,
    }
}

/// Unclipped footprint of a position.
pub fn footprint_raw(pos: Vec2, size: f32) -> TexRect {
    footprint_from_centre(centre_texel(pos), size)
}

/// Footprint clipped to the world.
pub fn footprint(pos: Vec2, size: f32, ws: WorldSize) -> TexRect {
    footprint_raw(pos, size).clip(ws)
}
