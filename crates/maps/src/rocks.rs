//! Rocks (rev 4): one bit per cell, "has rock or not", over the whole map at full detail, per layer group (Lower =
//! Ground rocks, Higher = Crowd rocks). Set by rock_bits_system only when the statics change, never on camera moves.
//! Rock colour is always grey: Perlin noise of the position picks the shade (one of the grey buckets 7, 15, 23, 31).

use bevy_ecs::prelude::{Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::{IVec2, LayerGroup, Lod, Vec2, WorldSize, GREY_COLUMN};

use crate::cover::cover_hit;
use crate::grid::footprint_raw;
use crate::plugin::MapsMetrics;
use crate::statics::{StaticBase, StaticIndex};

/// Has rock or not, 1 bit per cell. Rows are padded to 64 cells: bit (x % 64) of word (y * words_per_row + x / 64).
/// layers[0] = Lower (Ground rocks), layers[1] = Higher (Crowd rocks).
#[derive(Resource, Clone, Debug)]
pub struct RockBits {
    pub w: u32,
    pub h: u32,
    pub words_per_row: u32,
    pub layers: [Vec<u64>; 2],
}

fn gi(g: LayerGroup) -> usize {
    match g {
        LayerGroup::Lower => 0,
        LayerGroup::Higher => 1,
    }
}

impl RockBits {
    pub fn new(ws: WorldSize) -> Self {
        let words_per_row = ws.w.div_ceil(64);
        let n = (words_per_row * ws.h) as usize;
        Self { w: ws.w, h: ws.h, words_per_row, layers: [vec![0; n], vec![0; n]] }
    }

    pub fn clear(&mut self) {
        for l in self.layers.iter_mut() {
            l.fill(0);
        }
    }

    /// Sets a cell's bit. Cells outside the map are ignored.
    pub fn set(&mut self, g: usize, x: i32, y: i32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = (y as u32 * self.words_per_row + x as u32 / 64) as usize;
        self.layers[g][i] |= 1u64 << (x as u32 % 64);
    }

    /// True if the cell has rock on the group's layer. False outside the map.
    pub fn get(&self, g: LayerGroup, cell: IVec2) -> bool {
        if cell.x < 0 || cell.y < 0 || cell.x >= self.w as i32 || cell.y >= self.h as i32 {
            return false;
        }
        let i = (cell.y as u32 * self.words_per_row + cell.x as u32 / 64) as usize;
        self.layers[gi(g)][i] >> (cell.x as u32 % 64) & 1 == 1
    }

    /// The word holding cells x..x+64 (x a multiple of 64) of row y.
    #[inline]
    fn word(&self, g: usize, wi: u32, y: u32) -> u64 {
        self.layers[g][(y * self.words_per_row + wi) as usize]
    }

    /// Rock cells in a texel of `lod` (0..=cpt²). A texel is 1, 2, 4 or 8 cells and aligned, so each of its rows
    /// lies inside one word.
    pub fn count(&self, g: LayerGroup, lod: Lod, texel: IVec2) -> u32 {
        self.count_at(gi(g), lod.cells_per_texel(), texel)
    }

    fn count_at(&self, g: usize, n: u32, texel: IVec2) -> u32 {
        let (x0, y0) = (texel.x as u32 * n, texel.y as u32 * n);
        if x0 >= self.w || y0 >= self.h {
            return 0;
        }
        let mask = (if n == 64 { u64::MAX } else { (1u64 << n) - 1 }) << (x0 % 64);
        let wi = x0 / 64;
        (y0..(y0 + n).min(self.h)).map(|y| (self.word(g, wi, y) & mask).count_ones()).sum()
    }

    /// Bytes held by both bit maps.
    pub fn bytes(&self) -> usize {
        (self.layers[0].len() + self.layers[1].len()) * 8
    }
}

/// Rock shade settings: Perlin noise with one period every `scale` cells picks a grey value row in rows.0..=rows.1
/// (0 = darkest, 3 = lightest).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct RockColour {
    pub scale: f32,
    pub rows: (u8, u8),
}

impl Default for RockColour {
    fn default() -> Self {
        Self { scale: 80.0, rows: (0, 3) }
    }
}

/// Integer hash of a lattice point (fixed, no seed).
#[inline]
fn lattice_hash(x: i32, y: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^ (h >> 16)
}

/// Gradient of a lattice point dotted with the offset: one of 8 directions.
#[inline]
fn grad(h: u32, dx: f32, dy: f32) -> f32 {
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let (gx, gy) = match h & 7 {
        0 => (1.0, 0.0),
        1 => (-1.0, 0.0),
        2 => (0.0, 1.0),
        3 => (0.0, -1.0),
        4 => (D, D),
        5 => (-D, D),
        6 => (D, -D),
        _ => (-D, -D),
    };
    gx * dx + gy * dy
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 2D Perlin gradient noise, about -0.7..0.7, 0 on every lattice point.
pub fn perlin2(p: Vec2) -> f32 {
    let (fx, fy) = (p.x.floor(), p.y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (dx, dy) = (p.x - fx, p.y - fy);
    let n00 = grad(lattice_hash(ix, iy), dx, dy);
    let n10 = grad(lattice_hash(ix + 1, iy), dx - 1.0, dy);
    let n01 = grad(lattice_hash(ix, iy + 1), dx, dy - 1.0);
    let n11 = grad(lattice_hash(ix + 1, iy + 1), dx - 1.0, dy - 1.0);
    let (u, v) = (fade(dx), fade(dy));
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    a + (b - a) * v
}

/// The grey bucket of a rock at a position in cells: row = rows.0 + floor(t x (rows.1 - rows.0 + 1)) with
/// t = 0.5 + 0.5 x perlin (stretched to about -1..1, clamped); bucket = row x 8 + GREY_COLUMN.
pub fn rock_bucket(rc: &RockColour, cell: Vec2) -> u8 {
    let (lo, hi) = (rc.rows.0.min(3), rc.rows.1.min(3).max(rc.rows.0.min(3)));
    let n = (perlin2(cell / rc.scale.max(1e-3)) * 1.4).clamp(-1.0, 1.0);
    let t = 0.5 + 0.5 * n;
    let span = (hi - lo + 1) as f32;
    let row = (lo + (t * span).floor() as u8).min(hi);
    row * 8 + GREY_COLUMN
}

/// After the static index: when StaticBase.version moved (index rebuilt or textures reallocated), clears both bit maps
/// and sets every cell each rock covers (after TexelCover and BlobShape). A rock is a static on Ground or Crowd.
pub fn rock_bits_system(
    index: Res<StaticIndex>,
    base: Res<StaticBase>,
    mut bits: ResMut<RockBits>,
    mut m: ResMut<MapsMetrics>,
    mut last: Local<Option<u64>>,
) {
    if *last == Some(base.version) {
        return;
    }
    *last = Some(base.version);
    bits.clear();
    let ws = WorldSize { w: bits.w, h: bits.h };
    let mut cells = 0u64;
    for e in index.entries.iter() {
        let g = match e.layer {
            ln_core::Layer::Ground => 0,
            ln_core::Layer::Crowd => 1,
            _ => continue,
        };
        let fp = footprint_raw(e.pos, e.size);
        let r = fp.clip(ws);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let hit = e.cover.is_none_or(|cv| cover_hit(cv, x as u32, y as u32))
                    && e.shape.is_none_or(|s| s.depth(fp, x, y).is_some());
                if hit {
                    bits.set(g, x, y);
                    cells += 1;
                }
            }
        }
    }
    m.rock_cells = cells;
}

/// Calls f(level, texel, rock count) for every texel with rock on group g at its hi level. Empty words skip 64 cells.
pub fn for_rock_texels(st: &lod::LodState, bits: &RockBits, g: usize, mut f: impl FnMut(Lod, IVec2, u32)) {
    for k in Lod::ALL {
        if !st.levels[k.0 as usize].active {
            continue;
        }
        let n = k.cells_per_texel();
        let r = st.window_rect(k).clip(WorldSize { w: bits.w, h: bits.h });
        if r.is_empty() {
            continue;
        }
        let (x0, x1) = (r.x0 as u32, r.x1 as u32);
        let (ty0, ty1) = (r.y0 as u32 / n, (r.y1 as u32).div_ceil(n));
        for ty in ty0..ty1 {
            let y0 = ty * n;
            let y1 = (y0 + n).min(bits.h);
            for wi in x0 / 64..=(x1 - 1) / 64 {
                let mut any = 0u64;
                for y in y0..y1 {
                    any |= bits.word(g, wi, y);
                }
                if any == 0 {
                    continue;
                }
                let (cx0, cx1) = ((wi * 64).max(x0), (wi * 64 + 64).min(x1));
                for tx in cx0 / n..cx1.div_ceil(n) {
                    let t = IVec2::new(tx as i32, ty as i32);
                    let c = bits.count_at(g, n, t);
                    if c == 0 || st.hi_at(IVec2::new((tx * n) as i32, y0 as i32)) != k {
                        continue;
                    }
                    f(k, t, c);
                }
            }
        }
    }
}
