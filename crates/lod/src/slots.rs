//! A few entries per texel, for every level. Each texel has `slots[k]` inline entries; the next
//! ones go to a fixed-capacity overflow list (linear scan, small), and past that they are dropped
//! and counted.

use bevy_math::{IVec2, UVec2};
use ln_core::{Lod, TexRect};

use crate::state::LodState;

pub struct LodSlots<T> {
    slots: [u8; 4],
    count: [Box<[u8]>; 4],
    data: [Box<[T]>; 4],
    overflow: Vec<(Lod, u32, T)>,
    overflow_cap: usize,
    /// Entries lost because the overflow list was full.
    pub dropped: u32,
    sides: [UVec2; 4],
    generation: u32,
}

impl<T: Copy + PartialEq + Default> LodSlots<T> {
    /// slots[k] entries per texel of level k. Overflow holds at most overflow_cap entries.
    pub fn new(st: &LodState, slots: [u8; 4], overflow_cap: usize) -> Self {
        let sides = Lod::ALL.map(|l| st.texels(l));
        let (count, data) = Self::alloc(&sides, slots);
        Self {
            slots,
            count,
            data,
            overflow: Vec::with_capacity(overflow_cap),
            overflow_cap,
            dropped: 0,
            sides,
            generation: st.generation,
        }
    }

    fn alloc(sides: &[UVec2; 4], slots: [u8; 4]) -> ([Box<[u8]>; 4], [Box<[T]>; 4]) {
        let n = sides.map(|s| (s.x * s.y) as usize);
        let count = n.map(|c| vec![0u8; c].into_boxed_slice());
        let data = [0, 1, 2, 3].map(|k| vec![T::default(); n[k] * slots[k] as usize].into_boxed_slice());
        (count, data)
    }

    /// Reallocates (empty) if the state's generation differs. True if it did.
    pub fn ensure(&mut self, st: &LodState) -> bool {
        if st.generation == self.generation {
            return false;
        }
        self.sides = Lod::ALL.map(|l| st.texels(l));
        let (count, data) = Self::alloc(&self.sides, self.slots);
        self.count = count;
        self.data = data;
        self.overflow.clear();
        self.generation = st.generation;
        true
    }

    /// Slot index of a world texel of this level: wrapped modulo the side, row-major.
    fn index(&self, lod: Lod, texel: IVec2) -> usize {
        let s = self.sides[lod.0 as usize];
        debug_assert!(s.x > 0 && s.y > 0, "level {} has no texture", lod.0);
        let x = crate::tex::wrap(texel.x, s.x as i32) as usize;
        let y = crate::tex::wrap(texel.y, s.y as i32) as usize;
        y * s.x as usize + x
    }

    /// Counts of this level go to 0 and its overflow entries are dropped.
    pub fn clear_level(&mut self, lod: Lod) {
        self.count[lod.0 as usize].fill(0);
        self.overflow.retain(|e| e.0 != lod);
    }

    /// Inline slot, else overflow, else dropped (counted). True if stored.
    pub fn push(&mut self, lod: Lod, texel: IVec2, v: T) -> bool {
        let k = lod.0 as usize;
        let i = self.index(lod, texel);
        let n = self.count[k][i];
        if n < self.slots[k] {
            let base = i * self.slots[k] as usize;
            self.data[k][base + n as usize] = v;
            self.count[k][i] = n + 1;
            true
        } else if self.overflow.len() < self.overflow_cap {
            self.overflow.push((lod, i as u32, v));
            true
        } else {
            self.dropped += 1;
            false
        }
    }

    /// Empties the texels of a rect (world texel coordinates) at one level, inline and overflow. Nothing when the
    /// level has no texture.
    pub fn clear_texels(&mut self, lod: Lod, texels: TexRect) {
        let k = lod.0 as usize;
        let s = self.sides[k];
        if s.x == 0 || s.y == 0 || texels.is_empty() {
            return;
        }
        let (w, h) = (texels.x1 - texels.x0, texels.y1 - texels.y0);
        let (sx, sy) = (s.x as i32, s.y as i32);
        // A slot index is in the rect when some texel of the rect wraps to it.
        let hit = |i: u32| {
            let (x, y) = ((i % s.x) as i32, (i / s.x) as i32);
            (x - texels.x0).rem_euclid(sx) < w && (y - texels.y0).rem_euclid(sy) < h
        };
        for ty in texels.y0..texels.y1 {
            for tx in texels.x0..texels.x1 {
                let i = self.index(lod, IVec2::new(tx, ty));
                self.count[k][i] = 0;
            }
        }
        self.overflow.retain(|e| e.0 != lod || !hit(e.1));
    }

    /// Inline entries, then the matching overflow entries.
    pub fn iter(&self, lod: Lod, texel: IVec2) -> impl Iterator<Item = T> + '_ {
        let k = lod.0 as usize;
        let i = self.index(lod, texel);
        let n = self.count[k][i] as usize;
        let base = i * self.slots[k] as usize;
        let idx = i as u32;
        self.data[k][base..base + n]
            .iter()
            .copied()
            .chain(self.overflow.iter().filter(move |e| e.0 == lod && e.1 == idx).map(|e| e.2))
    }

    /// Removes every entry of the texel that matches pred (swap-remove). Returns how many.
    pub fn remove(&mut self, lod: Lod, texel: IVec2, pred: impl Fn(&T) -> bool) -> usize {
        let k = lod.0 as usize;
        let i = self.index(lod, texel);
        let base = i * self.slots[k] as usize;
        let mut n = self.count[k][i] as usize;
        let mut removed = 0;
        let mut j = 0;
        while j < n {
            if pred(&self.data[k][base + j]) {
                self.data[k][base + j] = self.data[k][base + n - 1];
                n -= 1;
                removed += 1;
            } else {
                j += 1;
            }
        }
        self.count[k][i] = n as u8;
        let idx = i as u32;
        let mut m = 0;
        while m < self.overflow.len() {
            let e = self.overflow[m];
            if e.0 == lod && e.1 == idx && pred(&e.2) {
                self.overflow.swap_remove(m);
                removed += 1;
            } else {
                m += 1;
            }
        }
        removed
    }

    pub fn overflow_len(&self, lod: Lod) -> usize {
        self.overflow.iter().filter(|e| e.0 == lod).count()
    }

    /// Bytes per level: counts plus slot data.
    pub fn bytes(&self) -> [usize; 4] {
        [0, 1, 2, 3].map(|k| self.count[k].len() + self.data[k].len() * std::mem::size_of::<T>())
    }
}
