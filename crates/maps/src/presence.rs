//! Presence per colour bucket: 32 buckets, 4 bits each (0..=15, the share of the texel that holds the bucket).

use ln_core::ColorMask;
use lod::{LodValue, Reduce};

/// 32 buckets x 4 bits = 16 bytes, stored as bit planes: bit b of plane i is bit i of bucket b's amount (0..=15).
/// A plane is a ColorMask-shaped word, so whole-texel questions are single word operations.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Presence32(pub [u32; 4]);

/// Bit-sliced ripple-carry add of two N-plane numbers over all 32 lanes. Returns the sum planes and the carry out.
#[inline]
fn add_planes<const N: usize>(a: [u32; N], b: [u32; N]) -> ([u32; N], u32) {
    let mut s = [0u32; N];
    let mut c = 0u32;
    for i in 0..N {
        let x = a[i] ^ b[i];
        s[i] = x ^ c;
        c = (a[i] & b[i]) | (c & x);
    }
    (s, c)
}

impl Presence32 {
    pub fn get(&self, bucket: u8) -> u8 {
        let b = bucket as u32;
        let p = &self.0;
        (((p[0] >> b) & 1) | (((p[1] >> b) & 1) << 1) | (((p[2] >> b) & 1) << 2) | (((p[3] >> b) & 1) << 3)) as u8
    }

    /// One word with bit b set when bucket b is present. 0 when the texel is empty.
    #[inline]
    pub fn any(&self) -> u32 {
        self.0[0] | self.0[1] | self.0[2] | self.0[3]
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.any() == 0
    }

    fn set(&mut self, bucket: u8, n: u8) {
        let b = bucket as u32;
        let n = n.min(15) as u32;
        for (i, p) in self.0.iter_mut().enumerate() {
            *p = (*p & !(1 << b)) | (((n >> i) & 1) << b);
        }
    }

    /// Adds n to the bucket, saturating at 15.
    pub fn add(&mut self, bucket: u8, n: u8) {
        let n = n.min(15) as u32;
        let b = bucket as u32;
        let other = Presence32([(n & 1) << b, ((n >> 1) & 1) << b, ((n >> 2) & 1) << b, ((n >> 3) & 1) << b]);
        self.add_all(&other);
    }

    /// Adds every bucket of `other` (saturating at 15).
    pub fn add_all(&mut self, other: &Presence32) {
        let (mut s, c) = add_planes(self.0, other.0);
        for p in &mut s {
            *p |= c;
        }
        self.0 = s;
    }

    /// Every bucket becomes ceil(n x keep). keep 1 changes nothing; keep 0 clears everything.
    pub fn scale(&mut self, keep: f32) {
        if keep >= 1.0 {
            return;
        }
        if keep <= 0.0 {
            *self = Self::default();
            return;
        }
        let mut live = self.any();
        while live != 0 {
            let b = live.trailing_zeros() as u8;
            live &= live - 1;
            // The small epsilon keeps an exact product such as 15 x 0.3 from rounding up through f32 noise.
            let n = ((self.get(b) as f32) * keep - 1e-4).ceil().max(0.0) as u8;
            self.set(b, n);
        }
    }

    /// Sum over the buckets in range, capped at 15.
    pub fn in_range(&self, range: ColorMask) -> u8 {
        let m = range.0;
        let sum = (self.0[0] & m).count_ones()
            + ((self.0[1] & m).count_ones() << 1)
            + ((self.0[2] & m).count_ones() << 2)
            + ((self.0[3] & m).count_ones() << 3);
        sum.min(15) as u8
    }

    /// Buckets with presence above 0 (the v0 mask meaning).
    #[inline]
    pub fn mask(&self) -> ColorMask {
        ColorMask(self.any())
    }
}

impl LodValue for Presence32 {
    /// Mean per bucket, rounded up: (a + b + c + d + 3) / 4.
    fn reduce(r: Reduce, c: [Self; 4]) -> Self {
        assert!(r == Reduce::Mean, "Presence32 only reduces with Mean");
        let ext = |p: &Presence32| [p.0[0], p.0[1], p.0[2], p.0[3], 0, 0];
        let (ab, _) = add_planes(ext(&c[0]), ext(&c[1]));
        let (cd, _) = add_planes(ext(&c[2]), ext(&c[3]));
        let (sum, _) = add_planes(ab, cd);
        let (sum, _) = add_planes(sum, [!0, !0, 0, 0, 0, 0]);
        Presence32([sum[2], sum[3], sum[4], sum[5]])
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

    // ---- scalar reference: a plain array with the old formulas ----

    type Model = [u8; 32];

    fn to_model(p: &Presence32) -> Model {
        let mut m = [0u8; 32];
        for b in 0..32u8 {
            m[b as usize] = p.get(b);
        }
        m
    }

    fn from_model(m: &Model) -> Presence32 {
        let mut p = Presence32::default();
        for b in 0..32u8 {
            p.set(b, m[b as usize]);
        }
        p
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        /// A random presence; about half the buckets empty, some full, so every range of values occurs.
        fn presence(&mut self) -> Model {
            let mut m = [0u8; 32];
            for v in &mut m {
                let r = self.next();
                *v = match r % 4 {
                    0 | 1 => 0,
                    2 => ((r >> 8) % 16) as u8,
                    _ => (12 + (r >> 8) % 4) as u8,
                };
            }
            m
        }
    }

    fn samples() -> Vec<Model> {
        let mut r = Rng(0x9E3779B97F4A7C15);
        (0..300).map(|_| r.presence()).collect()
    }

    #[test]
    fn get_matches_model() {
        for m in samples() {
            let p = from_model(&m);
            for b in 0..32u8 {
                assert_eq!(p.get(b), m[b as usize]);
            }
            assert_eq!(to_model(&p), m);
        }
    }

    #[test]
    fn mask_matches_model() {
        for m in samples() {
            let p = from_model(&m);
            let want = (0..32u8).filter(|&b| m[b as usize] > 0).fold(ColorMask::EMPTY, |a, b| a.with(b));
            assert_eq!(p.mask(), want);
            assert_eq!(p.any(), want.0);
            assert_eq!(p.is_empty(), want.0 == 0);
        }
    }

    #[test]
    fn in_range_matches_model() {
        let mut r = Rng(12345);
        for m in samples() {
            let p = from_model(&m);
            let mask = ColorMask(r.next() as u32);
            let want = mask.iter().map(|b| m[b as usize] as u32).sum::<u32>().min(15) as u8;
            assert_eq!(p.in_range(mask), want);
        }
    }

    #[test]
    fn add_matches_model() {
        let mut r = Rng(777);
        for m in samples() {
            let mut p = from_model(&m);
            let mut want = m;
            for _ in 0..4 {
                let b = (r.next() % 32) as u8;
                let n = (r.next() % 20) as u8;
                p.add(b, n);
                want[b as usize] = want[b as usize].saturating_add(n).min(15);
            }
            assert_eq!(to_model(&p), want);
        }
    }

    #[test]
    fn add_all_matches_model() {
        let s = samples();
        for (a, b) in s.iter().zip(s.iter().rev()) {
            let mut p = from_model(a);
            p.add_all(&from_model(b));
            let want: Model = std::array::from_fn(|i| (a[i] + b[i]).min(15));
            assert_eq!(to_model(&p), want);
        }
    }

    #[test]
    fn reduce_mean_matches_model() {
        let s = samples();
        for w in s.windows(4) {
            let got = Presence32::reduce(Reduce::Mean, [from_model(&w[0]), from_model(&w[1]), from_model(&w[2]), from_model(&w[3])]);
            let want: Model = std::array::from_fn(|i| ((w[0][i] + w[1][i] + w[2][i] + w[3][i] + 3) / 4) as u8);
            assert_eq!(to_model(&got), want);
        }
    }

    #[test]
    fn scale_matches_model() {
        for keep in [0.3f32, 0.5, 0.999, 0.0, 1.0] {
            for m in samples() {
                let mut p = from_model(&m);
                p.scale(keep);
                let want: Model = if keep >= 1.0 {
                    m
                } else if keep <= 0.0 {
                    [0; 32]
                } else {
                    std::array::from_fn(|i| if m[i] > 0 { ((m[i] as f32) * keep - 1e-4).ceil().max(0.0) as u8 } else { 0 })
                };
                assert_eq!(to_model(&p), want, "keep {keep}");
            }
        }
    }

    #[test]
    fn edge_cases() {
        let full = from_model(&[15; 32]);
        let mut p = full;
        p.add_all(&full);
        assert_eq!(p, full);
        let mean = Presence32::reduce(Reduce::Mean, [full; 4]);
        assert_eq!(mean, full);
        let mut one = Presence32::default();
        one.add(7, 1);
        let m = Presence32::reduce(Reduce::Mean, [one, Presence32::default(), Presence32::default(), Presence32::default()]);
        assert_eq!(m.get(7), 1);
        assert_eq!(m.mask(), ColorMask::from_bucket(7));
    }
}
