//! Level textures: where each level's texture sits, which levels are used at the current zoom, and
//! the queries that tell a system which levels a cell has. A cell has every level from 0 up to its
//! zone's finest (hi_at); systems ask for a local detail 0..=3 and resolve() maps it to a level the
//! cell has. All of it follows from the cell, the settings and the viewport (centre and zoom).

use bevy_ecs::message::Message;
use bevy_ecs::resource::Resource;
use bevy_math::{IVec2, UVec2};
use ln_core::{to_texel, Lod, TexRect, WorldSize};

use crate::settings::{max_level, resolve_local, shift_at, window_cells, LodSettings, Viewport, Zone};

/// One level's window, in whole chunks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LevelWindow {
    /// World chunk of the window's top-left.
    pub origin_chunk: IVec2,
    /// Fixed after a build. Zero when the level has no texture (LOD off, levels 0..2).
    pub size_chunks: UVec2,
    /// Some zone uses this level at the current shift (level k is used when k <= 3 - shift).
    pub active: bool,
}

#[derive(Resource, Clone, Debug, PartialEq)]
pub struct LodState {
    pub levels: [LevelWindow; 4],
    pub world: WorldSize,
    pub chunk: u32,
    pub enabled: bool,
    /// Zoom steps the zoom is below, 0..=3.
    pub shift: u8,
    /// Zone rects A, B, C in cells at the current shift: zone z is the window of level 3 - z - shift
    /// (the whole world when that level is 0 or less), centred on the camera chunk. Nested: A ⊆ B ⊆ C.
    pub zone_rects: [TexRect; 3],
    /// Bumped when the settings or the world change; textures reallocate when it differs.
    pub generation: u32,
}

impl Default for LodState {
    fn default() -> Self {
        Self {
            levels: Default::default(),
            world: WorldSize::V0,
            chunk: 64,
            enabled: false,
            shift: 0,
            zone_rects: [TexRect::default(); 3],
            generation: 0,
        }
    }
}

/// Whole chunks of one level's window that have to be (re)filled.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunksExposed {
    pub lod: Lod,
    /// Cells, whole chunks.
    pub rect: TexRect,
}

/// Chunk sizes per level. LOD on: from the settings. LOD off: level 3 is the world, the rest 0.
pub fn sizes_chunks(s: &LodSettings, world: WorldSize) -> [UVec2; 4] {
    let world_chunks = UVec2::new(world.w.div_ceil(s.chunk), world.h.div_ceil(s.chunk));
    let mut out = [UVec2::ZERO; 4];
    for lod in Lod::ALL {
        let i = lod.0 as usize;
        out[i] = if !s.enabled {
            if lod.0 == 3 { world_chunks } else { UVec2::ZERO }
        } else {
            window_cells(lod, s, world) / s.chunk
        };
    }
    out
}

/// Cells of `size` centred on the camera chunk, clamped into the world, in whole chunks.
pub fn centred_rect(s: &LodSettings, world: WorldSize, vp: &Viewport, size: UVec2) -> TexRect {
    let chunk = s.chunk as i32;
    let size = (size / s.chunk).as_ivec2();
    let world_chunks = UVec2::new(world.w.div_ceil(s.chunk), world.h.div_ceil(s.chunk)).as_ivec2();
    let size = size.min(world_chunks);
    let c = to_texel(vp.centre);
    let o = IVec2::new(
        (c.x.div_euclid(chunk) - size.x / 2).clamp(0, (world_chunks.x - size.x).max(0)),
        (c.y.div_euclid(chunk) - size.y / 2).clamp(0, (world_chunks.y - size.y).max(0)),
    );
    TexRect { x0: o.x * chunk, y0: o.y * chunk, x1: (o.x + size.x) * chunk, y1: (o.y + size.y) * chunk }
}

/// Zone rects A, B, C at a shift: zone z is the window of level 3 - z - shift, centred on the camera. An index
/// of 0 or less is the whole world. So zone A always holds the viewport plus its margin, at every zoom. Empty when
/// LOD is off.
pub fn zone_rects(s: &LodSettings, world: WorldSize, vp: &Viewport, shift: u8) -> [TexRect; 3] {
    if !s.enabled {
        return [TexRect::default(); 3];
    }
    [0, 1, 2].map(|z| {
        let index = 3 - z as i32 - shift as i32;
        if index <= 0 {
            return TexRect { x0: 0, y0: 0, x1: world.w as i32, y1: world.h as i32 };
        }
        centred_rect(s, world, vp, window_cells(Lod(index as u8), s, world))
    })
}

/// Level k is used at a shift when k <= 3 - shift (level 0 always).
pub fn level_used(lod: Lod, shift: u8) -> bool {
    lod.0 == 0 || lod.0 as i32 <= 3 - shift as i32
}

/// (active, origin in chunks) of one level for the current viewport and shift. The origin is the camera's
/// chunk minus half the size, clamped into the world (the same rule as the zone rects, so a zone is
/// inside the textures of its levels). It is kept on the camera even when the level is unused.
pub fn placement(s: &LodSettings, world: WorldSize, vp: &Viewport, lod: Lod, shift: u8) -> (bool, IVec2) {
    if !s.enabled {
        return (lod.0 == 3, IVec2::ZERO);
    }
    let chunk = s.chunk as i32;
    let size = sizes_chunks(s, world)[lod.0 as usize].as_ivec2();
    let world_chunks = UVec2::new(world.w.div_ceil(s.chunk), world.h.div_ceil(s.chunk)).as_ivec2();
    let active = level_used(lod, shift);
    let c = to_texel(vp.centre);
    let origin = IVec2::new(
        (c.x.div_euclid(chunk) - size.x / 2).clamp(0, (world_chunks.x - size.x).max(0)),
        (c.y.div_euclid(chunk) - size.y / 2).clamp(0, (world_chunks.y - size.y).max(0)),
    );
    (active, origin)
}

impl LodState {
    /// Pure. Sizes from the settings and world; active and origin from the viewport, at x1.
    pub fn build(s: &LodSettings, world: WorldSize, vp: &Viewport) -> Self {
        Self::build_at(s, world, vp, 1.0)
    }

    /// As build, at a sim speed (speed_shift).
    pub fn build_at(s: &LodSettings, world: WorldSize, vp: &Viewport, speed: f64) -> Self {
        let shift = shift_at(vp.zoom, speed, s, world);
        let sizes = sizes_chunks(s, world);
        let mut levels: [LevelWindow; 4] = Default::default();
        for lod in Lod::ALL {
            let i = lod.0 as usize;
            let (active, origin) = placement(s, world, vp, lod, shift);
            levels[i] = LevelWindow {
                origin_chunk: origin,
                size_chunks: sizes[i],
                active,
            };
        }
        Self {
            levels,
            world,
            chunk: s.chunk,
            enabled: s.enabled,
            shift,
            zone_rects: zone_rects(s, world, vp, shift),
            generation: 0,
        }
    }

    /// Cells of a level's texture, whether or not the level is used. Level 3 - z is zone z's rect.
    pub fn level_rect(&self, lod: Lod) -> TexRect {
        let w = &self.levels[lod.0 as usize];
        let c = self.chunk as i32;
        let x0 = w.origin_chunk.x * c;
        let y0 = w.origin_chunk.y * c;
        TexRect {
            x0,
            y0,
            x1: x0 + w.size_chunks.x as i32 * c,
            y1: y0 + w.size_chunks.y as i32 * c,
        }
    }

    /// The cell's zone: A inside zone_rects[0], B inside [1], C inside [2], else D. LOD off: A.
    pub fn zone_of(&self, cell: IVec2) -> Zone {
        if !self.enabled {
            return Zone::A;
        }
        for (z, r) in [Zone::A, Zone::B, Zone::C].into_iter().zip(self.zone_rects) {
            if r.contains(cell.x, cell.y) {
                return z;
            }
        }
        Zone::D
    }

    /// The finest level the cell has: the level it is written at. Every coarser level is built
    /// from it by downsampling. LOD off: 3 (and level 3 is the only one).
    pub fn hi_at(&self, cell: IVec2) -> Lod {
        if !self.enabled {
            return Lod::L3;
        }
        max_level(self.zone_of(cell), self.shift)
    }

    /// The cell has this level: any level from 0 up to hi_at. LOD off: level 3 only.
    pub fn has(&self, lod: Lod, cell: IVec2) -> bool {
        if !self.enabled {
            return lod == Lod::L3;
        }
        lod <= self.hi_at(cell)
    }

    /// Every cell of the world that has this level (has() is true inside, false outside): the zones are nested, so it is
    /// one rect. Empty when no cell has it.
    pub fn has_rect(&self, lod: Lod) -> TexRect {
        let world = TexRect { x0: 0, y0: 0, x1: self.world.w as i32, y1: self.world.h as i32 };
        if !self.enabled {
            return if lod == Lod::L3 { world } else { TexRect::default() };
        }
        if lod == Lod::L0 {
            return world;
        }
        let zone = 3 - self.shift as i32 - lod.0 as i32;
        if zone < 0 {
            return TexRect::default();
        }
        let r = self.zone_rects[zone as usize];
        TexRect { x0: r.x0.max(0), y0: r.y0.max(0), x1: r.x1.min(world.x1), y1: r.y1.min(world.y1) }
    }

    /// The level a read of `want` at the cell uses: want, or hi_at when want is finer than the cell
    /// has. LOD off: 3.
    pub fn clamp_level(&self, want: Lod, cell: IVec2) -> Lod {
        if !self.enabled {
            return Lod::L3;
        }
        want.min(self.hi_at(cell))
    }

    /// The level for a local detail (0 = coarsest wanted ..= 3 = finest wanted) at the cell:
    /// round(local * hi_at / 3). LOD off: 3.
    pub fn resolve(&self, local: u8, cell: IVec2) -> Lod {
        if !self.enabled {
            return Lod::L3;
        }
        resolve_local(local, self.hi_at(cell))
    }

    /// Cells of the window; empty when inactive.
    pub fn window_rect(&self, lod: Lod) -> TexRect {
        let w = &self.levels[lod.0 as usize];
        if !w.active {
            return TexRect::default();
        }
        let c = self.chunk as i32;
        let x0 = w.origin_chunk.x * c;
        let y0 = w.origin_chunk.y * c;
        TexRect {
            x0,
            y0,
            x1: x0 + w.size_chunks.x as i32 * c,
            y1: y0 + w.size_chunks.y as i32 * c,
        }
    }

    /// Texture side in texels; 0 x 0 when the level has no texture. Chunk is a multiple of 8, so
    /// the division is exact.
    pub fn texels(&self, lod: Lod) -> UVec2 {
        let w = &self.levels[lod.0 as usize];
        (w.size_chunks * self.chunk) / lod.cells_per_texel()
    }

    /// Active and the cell is inside the window.
    pub fn covers(&self, lod: Lod, cell: IVec2) -> bool {
        self.levels[lod.0 as usize].active && self.window_rect(lod).contains(cell.x, cell.y)
    }

    /// The first texel of the window in this level's texel coordinates.
    pub fn window_origin_texel(&self, lod: Lod) -> IVec2 {
        let o = self.levels[lod.0 as usize].origin_chunk * self.chunk as i32;
        o >> lod.shift()
    }

}
