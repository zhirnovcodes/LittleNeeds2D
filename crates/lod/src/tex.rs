//! One value per texel, for every level. Wrapped addressing: a level's texture is its window
//! folded modulo its side, so moving a window by whole chunks keeps every surviving texel in place.

use bevy_math::{IVec2, UVec2};
use bevy_tasks::{ComputeTaskPool, ParallelSliceMut, TaskPool};
use ln_core::{ColorMask, Lod, TexRect};

use crate::state::LodState;

/// How a 2 x 2 block of finer texels reduces to one coarser texel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reduce {
    Or,
    Max,
    Mean,
    Sum,
}

/// Values that can be stored per texel and reduced from four children.
pub trait LodValue: Copy + Send + Sync + 'static {
    fn reduce(r: Reduce, c: [Self; 4]) -> Self;
}

impl LodValue for f32 {
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        match r {
            Reduce::Max => c[0].max(c[1]).max(c[2]).max(c[3]),
            Reduce::Mean => (c[0] + c[1] + c[2] + c[3]) / 4.0,
            Reduce::Sum => c[0] + c[1] + c[2] + c[3],
            Reduce::Or => panic!("Reduce::Or is not defined for f32"),
        }
    }
}

impl LodValue for ColorMask {
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        match r {
            Reduce::Or => c[0] | c[1] | c[2] | c[3],
            _ => panic!("ColorMask only reduces with Or"),
        }
    }
}

impl LodValue for u32 {
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        match r {
            Reduce::Or => c[0] | c[1] | c[2] | c[3],
            Reduce::Max => c[0].max(c[1]).max(c[2]).max(c[3]),
            Reduce::Mean => ((c[0] as u64 + c[1] as u64 + c[2] as u64 + c[3] as u64) / 4) as u32,
            Reduce::Sum => c[0].saturating_add(c[1]).saturating_add(c[2]).saturating_add(c[3]),
        }
    }
}

/// One texture per level, each sized by the state's windows.
pub struct LodTex<T> {
    levels: [Box<[T]>; 4],
    sides: [UVec2; 4],
    generation: u32,
    clear: T,
    /// The finest level that has a texture. Finer levels are empty (see new_upto).
    top: Lod,
}

impl<T: LodValue> LodTex<T> {
    /// Allocates texels(k) per level, filled with clear.
    pub fn new(st: &LodState, clear: T) -> Self {
        Self::new_upto(st, clear, Lod::L3)
    }

    /// As new, but levels finer than `top` get an empty texture (0 texels). Reads and writes must stay at or below
    /// `top`; ensure keeps the same top.
    pub fn new_upto(st: &LodState, clear: T, top: Lod) -> Self {
        let sides = Lod::ALL.map(|l| if l > top { UVec2::ZERO } else { st.texels(l) });
        let levels = sides.map(|s| vec![clear; (s.x * s.y) as usize].into_boxed_slice());
        Self {
            levels,
            sides,
            generation: st.generation,
            clear,
            top,
        }
    }

    /// The finest level with a texture (L3 for new).
    pub fn top(&self) -> Lod {
        self.top
    }

    /// True when every level has the side the state gives it (empty levels above the top count as 0 x 0).
    pub fn fits(&self, st: &LodState) -> bool {
        Lod::ALL.iter().all(|&l| self.sides[l.0 as usize] == if l > self.top { UVec2::ZERO } else { st.texels(l) })
    }

    /// Reallocates (filled with clear) if the state's generation differs. True if it did.
    pub fn ensure(&mut self, st: &LodState) -> bool {
        if st.generation == self.generation {
            return false;
        }
        *self = Self::new_upto(st, self.clear, self.top);
        true
    }

    /// Slot of a world texel of this level: wrapped modulo the side, row-major.
    pub fn idx(&self, lod: Lod, texel: IVec2) -> usize {
        let s = self.sides[lod.0 as usize];
        debug_assert!(s.x > 0 && s.y > 0, "level {} has no texture", lod.0);
        let x = wrap(texel.x, s.x as i32);
        let y = wrap(texel.y, s.y as i32);
        (y as usize) * s.x as usize + x as usize
    }

    pub fn clear_level(&mut self, lod: Lod) {
        self.levels[lod.0 as usize].fill(self.clear);
    }

    pub fn texel_mut(&mut self, lod: Lod, texel: IVec2) -> &mut T {
        let i = self.idx(lod, texel);
        &mut self.levels[lod.0 as usize][i]
    }

    /// The stored texel of a world texel of this level, whatever the cells' levels are (for views
    /// that show a texture as it is). Systems read through get / sample instead.
    pub fn texel_ref(&self, lod: Lod, texel: IVec2) -> &T {
        &self.levels[lod.0 as usize][self.idx(lod, texel)]
    }

    fn texel(&self, lod: Lod, texel: IVec2) -> T {
        self.levels[lod.0 as usize][self.idx(lod, texel)]
    }

    /// Applies f to the texel of the cell's hi level. Returns that level.
    pub fn write(&mut self, st: &LodState, cell: IVec2, f: impl FnOnce(&mut T)) -> Lod {
        let lod = st.hi_at(cell);
        f(self.texel_mut(lod, lod.texel_of(cell)));
        lod
    }

    /// The value at a cell of a level. None unless the cell is in the world and has the level
    /// (0 ..= hi_at): other texels are never read.
    pub fn get(&self, st: &LodState, lod: Lod, cell: IVec2) -> Option<T> {
        if !in_world(st, cell) || !st.has(lod, cell) {
            return None;
        }
        Some(self.texel(lod, lod.texel_of(cell)))
    }

    /// Reads `want`, or hi_at when want is finer than the cell has. Returns the value and the level
    /// used. None only for a cell outside the world.
    pub fn sample(&self, st: &LodState, want: Lod, cell: IVec2) -> Option<(T, Lod)> {
        if !in_world(st, cell) {
            return None;
        }
        let lod = st.clamp_level(want, cell);
        Some((self.texel(lod, lod.texel_of(cell)), lod))
    }

    /// Reads a local detail (0 = coarsest wanted ..= 3 = finest wanted), resolved at the cell to
    /// round(local * hi_at / 3). Returns the value and the level used. None only outside the world.
    pub fn get_local(&self, st: &LodState, local: u8, cell: IVec2) -> Option<(T, Lod)> {
        if !in_world(st, cell) {
            return None;
        }
        let lod = st.resolve(local, cell);
        Some((self.texel(lod, lod.texel_of(cell)), lod))
    }

    /// Calls f with the world texel of every texel of this level that covers rect and lies in the
    /// level's window.
    pub fn for_each_texel(&mut self, st: &LodState, lod: Lod, rect: TexRect, mut f: impl FnMut(IVec2, &mut T)) {
        let win = st.window_rect(lod);
        let r = TexRect {
            x0: rect.x0.max(win.x0),
            y0: rect.y0.max(win.y0),
            x1: rect.x1.min(win.x1),
            y1: rect.y1.min(win.y1),
        };
        if r.is_empty() {
            return;
        }
        let t0 = lod.texel_of(IVec2::new(r.x0, r.y0));
        let t1 = lod.texel_of(IVec2::new(r.x1 - 1, r.y1 - 1)) + IVec2::ONE;
        for ty in t0.y..t1.y {
            for tx in t0.x..t1.x {
                let t = IVec2::new(tx, ty);
                f(t, self.texel_mut(lod, t));
            }
        }
    }

    /// downsample_by with the reduce rule of r.
    pub fn downsample(&mut self, st: &LodState, r: Reduce) {
        self.downsample_by(st, move |c| T::reduce(r, c));
    }

    /// Builds every level below each cell's hi: for k = 3, 2, 1 in that order, each level-(k-1)
    /// texel whose cells have hi >= k becomes f(its four level-k children), so a chain hi -> ... -> 0.
    /// No other texel is touched. Zones are whole chunks and a level-0 texel is 8 cells, so a texel
    /// never straddles two zones.
    pub fn downsample_by(&mut self, st: &LodState, f: impl Fn([T; 4]) -> T + Sync) {
        let pool = ComputeTaskPool::get_or_init(TaskPool::new);
        for k in (1..4usize).rev() {
            if !st.levels[k].active {
                continue;
            }
            let dst_side = self.sides[k - 1];
            let src_side = self.sides[k];
            if dst_side.x == 0 || dst_side.y == 0 || src_side.x == 0 || src_side.y == 0 {
                continue;
            }
            let src_lod = Lod(k as u8);
            let dst_cpt = Lod(k as u8 - 1).cells_per_texel() as i32;
            let dst_o = st.window_origin_texel(Lod(k as u8 - 1));
            let src_o = st.window_origin_texel(Lod(k as u8));
            let src_lo = src_o;
            let src_hi = src_o + src_side.as_ivec2();
            let (lo, hi) = self.levels.split_at_mut(k);
            let dst = &mut lo[k - 1];
            let src: &[T] = &hi[0];
            let dw = dst_side.x as usize;
            let dw_i = dst_side.x as i32;
            let dh_i = dst_side.y as i32;
            let sw_i = src_side.x as i32;
            let sh_i = src_side.y as i32;
            let sw = src_side.x as usize;
            let f = &f;
            dst.par_chunk_map_mut(pool, dw, |row, chunk| {
                let y = dst_o.y + wrap(row as i32 - dst_o.y, dh_i);
                let cy = 2 * y;
                if cy < src_lo.y || cy + 1 >= src_hi.y {
                    return;
                }
                let sy0 = wrap(cy, sh_i) as usize;
                let sy1 = wrap(cy + 1, sh_i) as usize;
                for (col, v) in chunk.iter_mut().enumerate() {
                    let x = dst_o.x + wrap(col as i32 - dst_o.x, dw_i);
                    let cx = 2 * x;
                    if cx < src_lo.x || cx + 1 >= src_hi.x {
                        continue;
                    }
                    let cell = IVec2::new(x, y) * dst_cpt;
                    if !in_world(st, cell) || st.hi_at(cell) < src_lod {
                        continue;
                    }
                    let sx0 = wrap(cx, sw_i) as usize;
                    let sx1 = wrap(cx + 1, sw_i) as usize;
                    let children = [
                        src[sy0 * sw + sx0],
                        src[sy0 * sw + sx1],
                        src[sy1 * sw + sx0],
                        src[sy1 * sw + sx1],
                    ];
                    *v = f(children);
                }
            });
        }
    }

    /// The whole texture of a level, row-major (wrapped slots, not world order).
    pub fn level(&self, lod: Lod) -> &[T] {
        &self.levels[lod.0 as usize]
    }

    pub fn level_mut(&mut self, lod: Lod) -> &mut [T] {
        &mut self.levels[lod.0 as usize]
    }

    /// Texture side of a level in texels; 0 x 0 when it has none.
    pub fn side(&self, lod: Lod) -> UVec2 {
        self.sides[lod.0 as usize]
    }

    /// Copies every level from a texture of the same shape: one memcpy per level.
    pub fn copy_from(&mut self, src: &Self) {
        assert_eq!(self.sides, src.sides, "LodTex sides differ");
        for k in 0..4 {
            self.levels[k].copy_from_slice(&src.levels[k]);
        }
    }

    /// Bytes per level.
    pub fn bytes(&self) -> [usize; 4] {
        [0, 1, 2, 3].map(|k| self.levels[k].len() * std::mem::size_of::<T>())
    }
}

/// `v.rem_euclid(side)` for side > 0, without a division when v is within one side of the range.
#[inline(always)]
pub fn wrap(v: i32, side: i32) -> i32 {
    if (v as u32) < side as u32 {
        v
    } else if v >= 0 && (v as u32) < 2 * side as u32 {
        v - side
    } else {
        v.rem_euclid(side)
    }
}

fn in_world(st: &LodState, cell: IVec2) -> bool {
    cell.x >= 0 && cell.y >= 0 && cell.x < st.world.w as i32 && cell.y < st.world.h as i32
}

impl LodValue for [f32; 3] {
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        let mut out = [0.0f32; 3];
        for i in 0..3 {
            out[i] = match r {
                Reduce::Max => c[0][i].max(c[1][i]).max(c[2][i]).max(c[3][i]),
                Reduce::Mean => (c[0][i] + c[1][i] + c[2][i] + c[3][i]) / 4.0,
                Reduce::Sum => c[0][i] + c[1][i] + c[2][i] + c[3][i],
                Reduce::Or => panic!("Reduce::Or is not defined for [f32; 3]"),
            };
        }
        out
    }
}
