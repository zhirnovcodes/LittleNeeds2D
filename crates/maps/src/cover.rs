//! Texel cover: a mask that paints only some texels of an entity's footprint. Colour only; comfort and nutrition
//! keep the full footprint. The mask is a hash of (texel, seed), so changing the seed reshuffles which texels show.

use bevy_ecs::component::Component;

/// Which texels of the footprint are painted. `share` is 0 (none) to 255 (all); `seed` changes the pattern.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexelCover {
    pub share: u8,
    pub seed: u32,
}

/// The murmur3 finaliser: a cheap bijective mix of 32 bits.
pub const fn fmix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

/// True if texel (x, y) is painted under `c`. Share 0 paints nothing and share 255 paints everything; in between,
/// a texel is painted when its hash byte is below `share`.
pub fn cover_hit(c: TexelCover, x: u32, y: u32) -> bool {
    match c.share {
        0 => false,
        255 => true,
        s => (fmix32(x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ c.seed) & 255) < s as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_extremes() {
        let none = TexelCover { share: 0, seed: 1 };
        let all = TexelCover { share: 255, seed: 1 };
        for x in 0..20 {
            for y in 0..20 {
                assert!(!cover_hit(none, x, y));
                assert!(cover_hit(all, x, y));
            }
        }
    }
}
