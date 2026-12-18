//! Presence per colour bucket: 32 buckets, 4 bits each (0..=15, the share of the texel that holds the bucket).

use ln_core::ColorMask;
use lod::{LodValue, Reduce};

/// 32 buckets x 4 bits = 16 bytes. Nibble b is bucket b's presence, 0..=15. Bucket b lives in byte b / 2, low nibble
/// for even b.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Presence32(pub [u8; 16]);

impl Presence32 {
    pub fn get(&self, bucket: u8) -> u8 {
        let b = bucket as usize;
        let byte = self.0[b / 2];
        if b % 2 == 0 { byte & 15 } else { byte >> 4 }
    }

    /// All nibbles as one number: bucket b is bits 4b..4b + 4. `bits() & bits_of(mask)` is 0 when no bucket of the mask is
    /// present.
    #[inline]
    pub fn bits(&self) -> u128 {
        u128::from_le_bytes(self.0)
    }

    /// The bits of every bucket in the mask, for bits().
    pub fn bits_of(mask: ColorMask) -> u128 {
        mask.iter().fold(0, |m, b| m | (15u128 << (4 * b as u32)))
    }

    fn set(&mut self, bucket: u8, n: u8) {
        let b = bucket as usize;
        let byte = &mut self.0[b / 2];
        let n = n.min(15);
        if b % 2 == 0 {
            *byte = (*byte & 0xF0) | n;
        } else {
            *byte = (*byte & 0x0F) | (n << 4);
        }
    }

    /// Adds n to the bucket, saturating at 15.
    pub fn add(&mut self, bucket: u8, n: u8) {
        let v = self.get(bucket).saturating_add(n).min(15);
        self.set(bucket, v);
    }

    /// Adds every nibble of `other` (saturating).
    pub fn add_all(&mut self, other: &Presence32) {
        for b in 0..32u8 {
            let n = other.get(b);
            if n > 0 {
                self.add(b, n);
            }
        }
    }

    /// Every nibble becomes ceil(n x keep). keep 1 changes nothing; keep 0 clears everything.
    pub fn scale(&mut self, keep: f32) {
        if keep >= 1.0 {
            return;
        }
        if keep <= 0.0 {
            *self = Self::default();
            return;
        }
        for b in 0..32u8 {
            let v = self.get(b);
            if v > 0 {
                // The small epsilon keeps an exact product such as 15 x 0.3 from rounding up through f32 noise.
                let n = ((v as f32) * keep - 1e-4).ceil().max(0.0) as u8;
                self.set(b, n);
            }
        }
    }

    /// Sum over the buckets in range, capped at 15.
    pub fn in_range(&self, range: ColorMask) -> u8 {
        let mut sum = 0u32;
        for b in range.iter() {
            sum += self.get(b) as u32;
        }
        sum.min(15) as u8
    }

    /// Buckets with presence above 0 (the v0 mask meaning).
    pub fn mask(&self) -> ColorMask {
        let mut m = ColorMask::EMPTY;
        for b in 0..32u8 {
            if self.get(b) > 0 {
                m = m.with(b);
            }
        }
        m
    }
}

impl LodValue for Presence32 {
    /// Mean per nibble, rounded up: (a + b + c + d + 3) / 4.
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        assert!(r == Reduce::Mean, "Presence32 only reduces with Mean");
        let mut out = Presence32::default();
        for b in 0..32u8 {
            let s: u32 = c.iter().map(|p| p.get(b) as u32).sum();
            out.set(b, ((s + 3) / 4) as u8);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nibbles_and_saturation() {
        let mut p = Presence32::default();
        p.add(3, 9);
        p.add(3, 9);
        p.add(4, 1);
        assert_eq!(p.get(3), 15);
        assert_eq!(p.get(4), 1);
        assert_eq!(p.get(5), 0);
        assert_eq!(p.mask(), ColorMask::from_bucket(3).with(4));
    }

    #[test]
    fn scale_rounds_up() {
        let mut p = Presence32::default();
        p.add(0, 15);
        p.scale(0.3);
        assert_eq!(p.get(0), 5);
        p.scale(0.0);
        assert_eq!(p, Presence32::default());
    }
}
