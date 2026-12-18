use ln_core::{to_texel, IVec2, Vec2};

// WorldSize, TexRect and TILE live in ln_core (lod needs them too). Re-exported so imports keep working.
pub use ln_core::{TexRect, WorldSize, TILE};

/// Max spill past the owner tile, = TILE / 2 (see tiles.rs).
pub const MARGIN: i32 = 8;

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
