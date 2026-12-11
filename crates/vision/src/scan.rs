//! The pure scan: no ECS, unit-tested. Works in texel units: a texel (x, y) has centre (x + 0.5, y + 0.5).

use arrayvec::ArrayVec;
use ln_core::{ColorMask, IVec2, LayerGroup, Vec2, VisionHit, VisionResult, MAX_VISION_TARGETS, TEXELS_PER_METRE};
use maps::{ColorMap, TexRect, WorldSize};

use crate::components::{Groups, VisionTarget};

/// Everything precomputed for one creature.
pub struct View {
    /// Texel units: metres x 10.
    pub centre: Vec2,
    /// range squared, in texels.
    pub r2: f32,
    /// The creature's own footprint (never seen).
    pub own: TexRect,
}

impl View {
    /// Centre from a position in metres, radius from a range in texels, own footprint from the body.
    pub fn new(pos: Vec2, range: u16, own: TexRect) -> Self {
        let r = range as f32;
        Self {
            centre: pos * TEXELS_PER_METRE,
            r2: r * r,
            own,
        }
    }
}

/// Squared distance from the view centre to a texel centre, in texel units. Same expression everywhere.
#[inline]
fn d2(v: &View, x: i32, y: i32) -> f32 {
    let dx = (x as f32 + 0.5) - v.centre.x;
    let dy = (y as f32 + 0.5) - v.centre.y;
    dx * dx + dy * dy
}

/// The 4.1 predicate, without the world clip: d2 <= range^2 and not in the own footprint.
pub fn in_view(v: &View, x: i32, y: i32) -> bool {
    d2(v, x, y) <= v.r2 && !v.own.contains(x, y)
}

/// Scans the circle and writes `out`: one hit per target, scanned count. `out.tick` is set by the caller.
///
/// Rows run top to bottom and each row left to right, so the first texel at the smallest distance wins a tie.
pub fn scan(
    map: &ColorMap,
    ws: WorldSize,
    v: &View,
    groups: Groups,
    targets: &[VisionTarget],
    out: &mut VisionResult,
) {
    assert!(targets.len() <= MAX_VISION_TARGETS, "a creature has at most {MAX_VISION_TARGETS} vision targets");
    let mut count = [0u32; MAX_VISION_TARGETS];
    let mut best = [f32::INFINITY; MAX_VISION_TARGETS];
    let mut nearest: [Option<IVec2>; MAX_VISION_TARGETS] = [None; MAX_VISION_TARGETS];
    let mut scanned = 0u32;

    // Per group: the targets that look in it and the OR of their masks. A texel whose seen mask
    // shares no bit with that OR is skipped without touching the targets (most texels).
    let plan = [LayerGroup::Lower, LayerGroup::Higher].map(|g| {
        let mut idx: ArrayVec<(usize, ColorMask), MAX_VISION_TARGETS> = ArrayVec::new();
        let mut any = ColorMask::EMPTY;
        if groups.includes(g) {
            for (i, t) in targets.iter().enumerate() {
                if t.group == g && !t.mask.is_empty() {
                    idx.push((i, t.mask));
                    any |= t.mask;
                }
            }
        }
        let grass = map.layer(g.grass()).mask.as_slice();
        let base = map.layer(g.base()).mask.as_slice();
        (idx, any, grass, base)
    });

    let w = ws.w as usize;
    let r = v.r2.sqrt();
    let ymin = ((v.centre.y - r).floor() as i32 - 1).max(0);
    let ymax = ((v.centre.y + r).ceil() as i32 + 1).min(ws.h as i32 - 1);
    for y in ymin..=ymax {
        let dy = (y as f32 + 0.5) - v.centre.y;
        let dy2 = dy * dy;
        let rem = v.r2 - dy2;
        if rem < 0.0 {
            continue;
        }
        // Exact chord: texel centres cx with (cx - c.x)^2 <= rem. Nudged inward/outward by the exact test.
        let half = rem.sqrt();
        let mut xmin = ((v.centre.x - half - 0.5).ceil() as i32).max(0);
        let mut xmax = ((v.centre.x + half - 0.5).floor() as i32).min(ws.w as i32 - 1);
        while xmin > 0 && d2(v, xmin - 1, y) <= v.r2 { xmin -= 1; }
        while xmin <= xmax && d2(v, xmin, y) > v.r2 { xmin += 1; }
        while xmax < ws.w as i32 - 1 && d2(v, xmax + 1, y) <= v.r2 { xmax += 1; }
        while xmax >= xmin && d2(v, xmax, y) > v.r2 { xmax -= 1; }
        if xmin > xmax {
            continue;
        }
        // The own footprint cuts at most one span out of this row.
        let (own_lo, own_hi) = if y >= v.own.y0 && y < v.own.y1 { (v.own.x0, v.own.x1 - 1) } else { (1, 0) };
        let cut = if own_lo <= own_hi { (own_hi.min(xmax) - own_lo.max(xmin) + 1).max(0) } else { 0 };
        scanned += (xmax - xmin + 1 - cut) as u32;

        let row = y as usize * w;
        for (idx, any, grass, base) in &plan {
            if idx.is_empty() {
                continue;
            }
            let g = &grass[row + xmin as usize..=row + xmax as usize];
            let b = &base[row + xmin as usize..=row + xmax as usize];
            for (k, (gm, bm)) in g.iter().zip(b).enumerate() {
                let m = if gm.is_empty() { *bm } else { *gm };
                if !m.contains_any(*any) {
                    continue;
                }
                let x = xmin + k as i32;
                if x >= own_lo && x <= own_hi {
                    continue;
                }
                let dist2 = d2(v, x, y);
                for &(i, mask) in idx {
                    if m.contains_any(mask) {
                        count[i] += 1;
                        if dist2 < best[i] {
                            best[i] = dist2;
                            nearest[i] = Some(IVec2::new(x, y));
                        }
                    }
                }
            }
        }
    }

    out.hits.clear();
    for i in 0..targets.len() {
        out.hits.push(VisionHit {
            count: count[i],
            nearest: nearest[i],
            dist: match nearest[i] {
                Some(_) => best[i].sqrt() / TEXELS_PER_METRE,
                None => f32::INFINITY,
            },
        });
    }
    out.scanned = scanned;
}
