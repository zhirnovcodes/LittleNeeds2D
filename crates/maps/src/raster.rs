//! Static raster: statics painted at cell resolution into a 64 x 64 chunk scratch, then reduced to one level's texels.
//! Only static comfort is rasterised here (rocks are the 1-bit RockBits map); grass never is.

use ln_core::IVec2;
use ln_core::{Lod, TexRect, WorldSize};

use crate::grid::footprint_raw;
use crate::statics::{StaticEntry, StaticIndex};

/// Cells per raster chunk side.
pub const CHUNK_CELLS: i32 = 64;

/// A chunk's cells, row-major, with the chunk origin. `at` is None outside the chunk.
pub struct ChunkCells<'a, T> {
    pub origin: IVec2,
    pub side: i32,
    pub data: &'a mut [T],
}

impl<T> ChunkCells<'_, T> {
    pub fn at(&mut self, cell: IVec2) -> Option<&mut T> {
        let d = cell - self.origin;
        if d.x < 0 || d.y < 0 || d.x >= self.side || d.y >= self.side {
            return None;
        }
        Some(&mut self.data[(d.y * self.side + d.x) as usize])
    }
}

/// What one cell of a chunk takes from the statics: comfort per collision group (0 Ground, 1 Crowd).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticCell {
    pub comfort: [f32; 2],
}

impl StaticCell {
    pub const CLEAR: Self = Self { comfort: [0.0; 2] };
}

/// Reused buffers for raster_chunk. Allocated once.
#[derive(Default)]
pub struct RasterScratch {
    pub cells: Vec<StaticCell>,
    pub ids: Vec<u32>,
}

/// Paints every candidate static of `chunk` (its footprints grown by one cell are searched) through `paint`,
/// into a chunk-sized scratch that starts at `init`. Returns the scratch. `paint` gets the static and the chunk's
/// cells; it writes only cells inside the chunk (ChunkCells::at returns None elsewhere).
pub fn raster_chunk<'a, T: Copy>(
    index: &StaticIndex,
    chunk: TexRect,
    scratch: &'a mut Vec<T>,
    ids: &mut Vec<u32>,
    init: T,
    mut paint: impl FnMut(&StaticEntry, &mut ChunkCells<T>),
) -> &'a mut [T] {
    let side = chunk.w();
    scratch.clear();
    scratch.resize((side * side) as usize, init);
    index.statics_in(chunk.expand(1), ids);
    let origin = IVec2::new(chunk.x0, chunk.y0);
    for &i in ids.iter() {
        let e = &index.entries[i as usize];
        let mut cells = ChunkCells { origin, side, data: scratch.as_mut_slice() };
        paint(e, &mut cells);
    }
    scratch.as_mut_slice()
}

/// Paint of one static into the static scratch: comfort (non-grass statics on Ground or Crowd), with its 1-cell ring.
pub fn paint_static(e: &StaticEntry, cells: &mut ChunkCells<StaticCell>, ws: WorldSize) {
    let fp_raw = footprint_raw(e.pos, e.size);
    let comfort_group = match e.layer {
        ln_core::Layer::Ground => Some(0usize),
        ln_core::Layer::Crowd => Some(1usize),
        _ => None,
    };
    let comfort_v = e.comfort.unwrap_or(0.0);
    if e.comfort.is_none() || comfort_group.is_none() {
        return;
    }
    let region = fp_raw.expand(1).clip(ws);
    for y in region.y0..region.y1 {
        for x in region.x0..region.x1 {
            let c = IVec2::new(x, y);
            let Some(cell) = cells.at(c) else { continue };
            let in_fp = fp_raw.contains(x, y);
            if let (Some(_), Some(cg)) = (e.comfort, comfort_group) {
                cell.comfort[cg] += if in_fp { comfort_v } else { comfort_v * 0.5 };
            }
        }
    }
}

/// Reduces a chunk scratch to level `lod`'s texels: copy at level 3, mean over the texel's cells above it. Calls
/// `put(local texel, comfort per group)` for each texel of the chunk.
pub fn reduce_chunk(scratch: &[StaticCell], side: i32, lod: Lod, mut put: impl FnMut(IVec2, [f32; 2])) {
    let cpt = lod.cells_per_texel() as i32;
    let n = (cpt * cpt) as u32;
    let texels = side / cpt;
    for ty in 0..texels {
        for tx in 0..texels {
            let mut comfort_sum = [0.0f32; 2];
            for j in 0..cpt {
                for i in 0..cpt {
                    let c = scratch[((ty * cpt + j) * side + tx * cpt + i) as usize];
                    for g in 0..2 {
                        comfort_sum[g] += c.comfort[g];
                    }
                }
            }
            let comfort = [comfort_sum[0] / n as f32, comfort_sum[1] / n as f32];
            put(IVec2::new(tx, ty), comfort);
        }
    }
}
