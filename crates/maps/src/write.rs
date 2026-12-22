//! The write rule shared by every fill: a footprint is split by the level its cells are written at (their finest
//! level, max_level of their zone). Downsampling then fills every coarser level down to 0 from it.
//! Each texel of that level gets the weight summed over the footprint's cells that lie in it.

use ln_core::IVec2;
use ln_core::{Lod, TexRect};
use lod::LodState;

/// Calls `f(level, texel, sum, cells_per_texel)` for every texel of a level k that holds cells of `region` whose finest
/// present level is k. `sum` is the total of `weight` over those cells, `cells_per_texel` is cpt(k)^2. A cell is visited at
/// exactly one level. Texels never straddle zones (zone edges are chunk aligned), so the first cell of a texel's
/// intersection decides the level.
pub fn for_hi_texels(
    st: &LodState,
    region: TexRect,
    mut weight: impl FnMut(IVec2) -> f32,
    mut f: impl FnMut(Lod, IVec2, f32, u32),
) {
    if region.is_empty() {
        return;
    }
    for k in Lod::ALL {
        let n = k.cells_per_texel();
        let t0 = k.texel_of(IVec2::new(region.x0, region.y0));
        let t1 = k.texel_of(IVec2::new(region.x1 - 1, region.y1 - 1));
        for ty in t0.y..=t1.y {
            for tx in t0.x..=t1.x {
                let t = IVec2::new(tx, ty);
                let cells = k.texel_rect(t);
                let r = TexRect {
                    x0: cells.x0.max(region.x0),
                    y0: cells.y0.max(region.y0),
                    x1: cells.x1.min(region.x1),
                    y1: cells.y1.min(region.y1),
                };
                if r.is_empty() || st.hi_at(IVec2::new(r.x0, r.y0)) != k {
                    continue;
                }
                let mut sum = 0.0f32;
                for (x, y) in r.cells() {
                    sum += weight(IVec2::new(x, y));
                }
                f(k, t, sum, n * n);
            }
        }
    }
}

/// Presence nibble for a count of cells out of n: ceil(15 x count / n). Anything present is at least 1.
pub fn presence_of(count: u32, n: u32) -> u8 {
    if count == 0 {
        return 0;
    }
    ((15 * count + n - 1) / n).min(15) as u8
}

/// As for_hi_texels, but nothing finer than `top` is visited on its own: a cell whose hi level is finer than `top` is
/// summed into its texel of level `top`. `f` gets `top` and that texel, with `cells_per_texel(top)²` as the divisor, the
/// same as for a cell of level `top`. Zones are chunk aligned, so a texel of `top` holds cells of one zone.
pub fn for_hi_texels_upto(
    st: &LodState,
    region: TexRect,
    top: Lod,
    mut weight: impl FnMut(IVec2) -> f32,
    mut f: impl FnMut(Lod, IVec2, f32, u32),
) {
    if region.is_empty() {
        return;
    }
    for k in Lod::ALL {
        if k > top {
            break;
        }
        let n = k.cells_per_texel();
        let t0 = k.texel_of(IVec2::new(region.x0, region.y0));
        let t1 = k.texel_of(IVec2::new(region.x1 - 1, region.y1 - 1));
        for ty in t0.y..=t1.y {
            for tx in t0.x..=t1.x {
                let t = IVec2::new(tx, ty);
                let cells = k.texel_rect(t);
                let r = TexRect {
                    x0: cells.x0.max(region.x0),
                    y0: cells.y0.max(region.y0),
                    x1: cells.x1.min(region.x1),
                    y1: cells.y1.min(region.y1),
                };
                if r.is_empty() {
                    continue;
                }
                let hi = st.hi_at(IVec2::new(r.x0, r.y0));
                let mine = if k == top { hi >= top } else { hi == k };
                if !mine {
                    continue;
                }
                let mut sum = 0.0f32;
                for (x, y) in r.cells() {
                    sum += weight(IVec2::new(x, y));
                }
                f(k, t, sum, n * n);
            }
        }
    }
}
