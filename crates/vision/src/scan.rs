//! The pure scans: no ECS, unit-tested. Near scan (4.1): per level, each texel whose first cell has that level, weighted
//! by presence. Long scan (4.2): a coarse pass on level 0, then a refine of the nearest candidates at the finest level.
//! Positions are in cells (texel units at level 3): a texel of level k has centre ((x + 0.5) cpt, (y + 0.5) cpt).

use arrayvec::ArrayVec;
use ln_core::{ColorMask, IVec2, LayerGroup, Lod, Vec2, VisionHit, VisionResult, MAX_VISION_TARGETS, TEXELS_PER_METRE};
use lod::LodState;
use maps::write::presence_of;
use maps::{ColorMap, Presence32, TexRect, WorldSize};

use crate::components::{Groups, VisionTarget};

/// Everything precomputed for one creature.
pub struct View {
    /// Cells: metres x 10.
    pub centre: Vec2,
    /// range squared, in cells squared.
    pub r2: f32,
    /// The creature's own footprint (cells).
    pub own: TexRect,
    /// The creature's own group and colour bucket: its footprint is written there (V-D2). None when not known.
    pub own_colour: Option<(LayerGroup, u8)>,
}

impl View {
    /// Centre from a position in metres, radius from a range in cells, own footprint from the body.
    pub fn new(pos: Vec2, range: u16, own: TexRect) -> Self {
        let r = range as f32;
        Self { centre: pos * TEXELS_PER_METRE, r2: r * r, own, own_colour: None }
    }

    /// The same view knowing the creature's own colour bucket and group.
    pub fn with_colour(self, group: LayerGroup, bucket: u8) -> Self {
        Self { own_colour: Some((group, bucket)), ..self }
    }
}

/// Squared distance from the view centre to a centre (cells).
#[inline]
fn d2c(v: &View, cx: f32, cy: f32) -> f32 {
    let dx = cx - v.centre.x;
    let dy = cy - v.centre.y;
    dx * dx + dy * dy
}

/// The 4.1 predicate at a level-3 cell: inside the circle and not in the own footprint.
pub fn in_view(v: &View, x: i32, y: i32) -> bool {
    d2c(v, x as f32 + 0.5, y as f32 + 0.5) <= v.r2 && !v.own.contains(x, y)
}

fn group_index(g: LayerGroup) -> usize {
    if g == LayerGroup::Lower { 0 } else { 1 }
}

/// Cells of `own` inside the texel rect.
fn own_cells(own: TexRect, t: TexRect) -> i32 {
    let w = own.x1.min(t.x1) - own.x0.max(t.x0);
    let h = own.y1.min(t.y1) - own.y0.max(t.y0);
    if w > 0 && h > 0 { w * h } else { 0 }
}

/// The presence of the target's bucket set in one texel, with the viewer's own presence taken out of its own bucket.
#[inline]
fn presence_in(p: Presence32, mask: ColorMask, own: Option<(u8, u8)>) -> u8 {
    let mut sum = 0u32;
    for b in mask.iter() {
        let mut v = p.get(b) as u32;
        if let Some((ob, sub)) = own {
            if ob == b {
                v = v.saturating_sub(sub as u32);
            }
        }
        sum += v;
    }
    sum.min(15) as u8
}

/// The own-presence subtraction for one target in one texel: (own bucket, presence the viewer wrote there).
#[inline]
fn own_sub(v: &View, g: LayerGroup, cells: i32, n: u32) -> Option<(u8, u8)> {
    match v.own_colour {
        Some((og, ob)) if og == g && cells > 0 => Some((ob, presence_of(cells as u32, n))),
        _ => None,
    }
}

/// World-clipped bounding box of the circle, in cells.
fn bbox(v: &View, ws: WorldSize) -> TexRect {
    let r = v.r2.sqrt();
    TexRect {
        x0: ((v.centre.x - r).floor() as i32 - 1).max(0),
        y0: ((v.centre.y - r).floor() as i32 - 1).max(0),
        x1: ((v.centre.x + r).ceil() as i32 + 1).min(ws.w as i32),
        y1: ((v.centre.y + r).ceil() as i32 + 1).min(ws.h as i32),
    }
}

/// The texels of level k whose corner cell is in a rect of cells.
fn texels_in(r: TexRect, k: Lod) -> TexRect {
    let n = k.cells_per_texel() as i32;
    let up = |v: i32| (v + n - 1).div_euclid(n);
    TexRect { x0: up(r.x0), y0: up(r.y0), x1: up(r.x1), y1: up(r.y1) }
}

/// The texels x0..x1 of row `ty` at level k whose centre is inside the circle (d2c <= r2). Empty: x0 >= x1.
fn circle_span(v: &View, k: Lod, ty: i32) -> (i32, i32) {
    let n = k.cells_per_texel() as f32;
    let cy = (ty as f32 + 0.5) * n;
    let dy = cy - v.centre.y;
    let rest = v.r2 - dy * dy;
    if rest < 0.0 {
        return (0, 0);
    }
    let w = rest.sqrt();
    // One texel too wide on both sides, then shrunk with the exact predicate.
    let inside = |x: i32| d2c(v, (x as f32 + 0.5) * n, cy) <= v.r2;
    let mut a = ((v.centre.x - w) / n - 0.5).floor() as i32 - 1;
    let mut b = ((v.centre.x + w) / n - 0.5).ceil() as i32 + 1;
    while a <= b && !inside(a) {
        a += 1;
    }
    while b >= a && !inside(b) {
        b -= 1;
    }
    (a, b + 1)
}

/// Takes x0..x1 out of every span.
fn cut_spans(spans: &mut ArrayVec<(i32, i32), 4>, x0: i32, x1: i32) {
    if x0 >= x1 {
        return;
    }
    let old = std::mem::take(spans);
    for (a, b) in old {
        for (a, b) in [(a, b.min(x0)), (a.max(x1), b)] {
            if a < b {
                spans.push((a, b));
            }
        }
    }
}

/// The near scan: writes `out` (one hit per target, scanned) and returns the texels examined per level.
/// Rows run top to bottom and left to right, finest level first (a tie keeps the first texel).
///
/// Each level's area is one rect minus the rect of the finer level, so the texels of a row are found once per row and
/// read straight from the texture. A texel without any target colour costs one comparison.
pub fn scan(map: &ColorMap, st: &LodState, ws: WorldSize, v: &View, groups: Groups, targets: &[VisionTarget], out: &mut VisionResult) -> [u64; 4] {
    debug_assert_eq!((st.world.w, st.world.h), (ws.w, ws.h), "the LOD state is for another world");
    assert!(targets.len() <= MAX_VISION_TARGETS, "a creature has at most {MAX_VISION_TARGETS} vision targets");
    let mut count = [0f32; MAX_VISION_TARGETS];
    let mut best = [f32::INFINITY; MAX_VISION_TARGETS];
    let mut nearest: [Option<IVec2>; MAX_VISION_TARGETS] = [None; MAX_VISION_TARGETS];
    let mut lods = [Lod::L3; MAX_VISION_TARGETS];
    let mut per_level = [0u64; 4];

    // Each target's buckets as presence bits (0: not looked for), and all of them per group.
    let mut bits = [0u128; MAX_VISION_TARGETS];
    let mut any = [0u128; 2];
    for (i, t) in targets.iter().enumerate() {
        if groups.includes(t.group) {
            bits[i] = Presence32::bits_of(t.mask);
            any[group_index(t.group)] |= bits[i];
        }
    }

    let r = v.r2.sqrt();
    for k in [Lod::L3, Lod::L2, Lod::L1, Lod::L0] {
        let area = texels_in(st.has_rect(k), k);
        if area.is_empty() {
            continue;
        }
        let finer = if k == Lod::L3 { TexRect::default() } else { texels_in(st.has_rect(Lod(k.0 + 1)), k) };
        let cpt = k.cells_per_texel();
        let n2 = cpt * cpt;
        let y0 = area.y0.max(((v.centre.y - r) / cpt as f32).floor() as i32 - 1);
        let y1 = area.y1.min(((v.centre.y + r) / cpt as f32).ceil() as i32 + 1);
        for ty in y0..y1 {
            let (a, b) = circle_span(v, k, ty);
            let (a, b) = (a.max(area.x0), b.min(area.x1));
            if a >= b {
                continue;
            }
            let mut spans: ArrayVec<(i32, i32), 4> = ArrayVec::new();
            spans.push((a, b));
            if ty >= finer.y0 && ty < finer.y1 {
                cut_spans(&mut spans, finer.x0, finer.x1);
            }
            if k == Lod::L3 && ty >= v.own.y0 && ty < v.own.y1 {
                // The own footprint is skipped at the finest level, as in v0 (not counted as scanned).
                cut_spans(&mut spans, v.own.x0, v.own.x1);
            }
            per_level[k.0 as usize] += spans.iter().map(|(a, b)| (b - a) as u64).sum::<u64>();
            for (gi, g) in [LayerGroup::Lower, LayerGroup::Higher].into_iter().enumerate() {
                if any[gi] == 0 {
                    continue;
                }
                let tex = &map.layers[gi];
                let (texels, width) = (tex.level(k), tex.side(k).x as usize);
                for &(a, b) in &spans {
                    let mut x = a;
                    while x < b {
                        // The window wraps inside the texture: read up to its right edge, then from its left edge.
                        let s = tex.idx(k, IVec2::new(x, ty));
                        let run = ((b - x) as usize).min(width - s % width);
                        for (i, p) in texels[s..s + run].iter().enumerate() {
                            let here = p.bits();
                            if here & any[gi] == 0 {
                                continue;
                            }
                            let tx = x + i as i32;
                            let corner = IVec2::new(tx, ty) * cpt as i32;
                            let tr = TexRect { x0: corner.x, y0: corner.y, x1: corner.x + cpt as i32, y1: corner.y + cpt as i32 };
                            let own = own_sub(v, g, own_cells(v.own, tr), n2);
                            let d2 = d2c(v, (tx as f32 + 0.5) * cpt as f32, (ty as f32 + 0.5) * cpt as f32);
                            for (i, t) in targets.iter().enumerate() {
                                if t.group != g || here & bits[i] == 0 {
                                    continue;
                                }
                                let w = presence_in(*p, t.mask, own);
                                if w == 0 {
                                    continue;
                                }
                                count[i] += w as f32 / 15.0 * n2 as f32;
                                if d2 < best[i] {
                                    best[i] = d2;
                                    nearest[i] = Some(corner + IVec2::splat(cpt as i32 / 2));
                                    lods[i] = k;
                                }
                            }
                        }
                        x += run as i32;
                    }
                }
            }
        }
    }

    out.hits.clear();
    for i in 0..targets.len() {
        out.hits.push(VisionHit {
            count: count[i],
            lod: lods[i],
            nearest: nearest[i],
            dist: match nearest[i] {
                Some(_) => best[i].sqrt() / TEXELS_PER_METRE,
                None => f32::INFINITY,
            },
        });
    }
    out.scanned = per_level.iter().sum::<u64>() as u32;
    per_level
}

/// Candidates kept per target by the coarse pass (refine_k is capped at this).
pub const MAX_REFINE: usize = 8;

/// Long-range scan (4.2): the coarse pass over level-0 texels (level 3 when LOD is off, where no level 0 exists), keeping
/// the refine_k nearest matching texels per target; then the refine over the finest texels inside each candidate.
/// Returns the texels examined (coarse + refine).
pub fn long_scan(map: &ColorMap, st: &LodState, ws: WorldSize, v: &View, groups: Groups, targets: &[VisionTarget], refine_k: usize, out: &mut ln_core::LongVisionResult) -> u32 {
    assert!(targets.len() <= MAX_VISION_TARGETS, "a creature has at most {MAX_VISION_TARGETS} vision targets");
    let k_max = refine_k.clamp(1, MAX_REFINE);
    let coarse = if st.enabled { Lod::L0 } else { Lod::L3 };
    let cpt = coarse.cells_per_texel();
    let n2 = cpt * cpt;
    let mut count = [0f32; MAX_VISION_TARGETS];
    let mut cand: [ArrayVec<(f32, IVec2), MAX_REFINE>; MAX_VISION_TARGETS] = std::array::from_fn(|_| ArrayVec::new());
    let mut scanned = 0u32;

    let b = bbox(v, ws);
    let shift = coarse.shift();
    let t0 = IVec2::new(b.x0 >> shift, b.y0 >> shift);
    let t1 = IVec2::new((b.x1 - 1) >> shift, (b.y1 - 1) >> shift);
    for ty in t0.y..=t1.y {
        for tx in t0.x..=t1.x {
            let cxf = (tx as f32 + 0.5) * cpt as f32;
            let cyf = (ty as f32 + 0.5) * cpt as f32;
            let d2 = d2c(v, cxf, cyf);
            if d2 > v.r2 {
                continue;
            }
            scanned += 1;
            let texel = IVec2::new(tx, ty);
            let corner = IVec2::new(tx << shift, ty << shift);
            let tr = TexRect { x0: corner.x, y0: corner.y, x1: corner.x + cpt as i32, y1: corner.y + cpt as i32 };
            let own = own_cells(v.own, tr);
            for (gi, g) in [LayerGroup::Lower, LayerGroup::Higher].into_iter().enumerate() {
                if !groups.includes(g) {
                    continue;
                }
                let p = *map.layers[gi].texel_ref(coarse, texel);
                if p == Presence32::default() {
                    continue;
                }
                for (i, t) in targets.iter().enumerate() {
                    if t.group != g || t.mask.is_empty() {
                        continue;
                    }
                    let w = presence_in(p, t.mask, own_sub(v, g, own, n2));
                    if w == 0 {
                        continue;
                    }
                    count[i] += w as f32 / 15.0 * n2 as f32;
                    // Keep the k_max nearest, earlier texels first on ties.
                    let list = &mut cand[i];
                    let pos = list.iter().position(|c| d2 < c.0).unwrap_or(list.len());
                    if pos < k_max {
                        if list.is_full() {
                            list.pop();
                        }
                        list.insert(pos, (d2, texel));
                    }
                }
            }
        }
    }

    // Refine: the finest texels inside each candidate, nearest match over the candidates.
    let mut best = [f32::INFINITY; MAX_VISION_TARGETS];
    let mut nearest: [Option<IVec2>; MAX_VISION_TARGETS] = [None; MAX_VISION_TARGETS];
    let mut lods = [Lod::L3; MAX_VISION_TARGETS];
    for (i, t) in targets.iter().enumerate() {
        let g = t.group;
        if !groups.includes(g) || t.mask.is_empty() {
            continue;
        }
        let gi = group_index(g);
        for &(_, ct) in cand[i].iter() {
            let block = coarse.texel_rect(ct);
            for cy in block.y0..block.y1 {
                for cx in block.x0..block.x1 {
                    let cell = IVec2::new(cx, cy);
                    let h = st.hi_at(cell);
                    let hs = h.shift();
                    if cx & ((1 << hs) - 1) != 0 || cy & ((1 << hs) - 1) != 0 {
                        continue; // not the corner of its finest texel: visited from the corner
                    }
                    let hcpt = h.cells_per_texel() as i32;
                    let texel = IVec2::new(cx >> hs, cy >> hs);
                    let tr = TexRect { x0: cx, y0: cy, x1: cx + hcpt, y1: cy + hcpt };
                    let own = own_cells(v.own, tr);
                    if h == Lod::L3 && own > 0 {
                        continue;
                    }
                    scanned += 1;
                    let p = *map.layers[gi].texel_ref(h, texel);
                    let w = presence_in(p, t.mask, own_sub(v, g, own, (hcpt * hcpt) as u32));
                    if w == 0 {
                        continue;
                    }
                    let c = IVec2::new(cx + hcpt / 2, cy + hcpt / 2);
                    let dc = d2c(v, (texel.x as f32 + 0.5) * hcpt as f32, (texel.y as f32 + 0.5) * hcpt as f32);
                    if dc < best[i] {
                        best[i] = dc;
                        nearest[i] = Some(c);
                        lods[i] = h;
                    }
                }
            }
        }
    }

    out.hits.clear();
    for i in 0..targets.len() {
        out.hits.push(VisionHit {
            count: count[i],
            lod: lods[i],
            nearest: nearest[i],
            dist: match nearest[i] {
                Some(_) => best[i].sqrt() / TEXELS_PER_METRE,
                None => f32::INFINITY,
            },
        });
    }
    out.scanned = scanned;
    scanned
}

/// The presence (0..=15) of one target in the cell's finest texel (hi_at), with the viewer's own presence there taken out
/// of its own bucket. Unlike scan, the own footprint is not skipped: a cell the viewer stands on still counts, minus
/// what the viewer wrote. Returns the level it was read at. A target with an empty mask has presence 0 here.
pub fn seen_at(map: &ColorMap, st: &LodState, v: &View, t: &VisionTarget, cell: IVec2) -> (u8, Lod) {
    let h = st.hi_at(cell);
    let hs = h.shift();
    let cpt = h.cells_per_texel() as i32;
    let texel = IVec2::new(cell.x >> hs, cell.y >> hs);
    let corner = IVec2::new(texel.x * cpt, texel.y * cpt);
    let tr = TexRect { x0: corner.x, y0: corner.y, x1: corner.x + cpt, y1: corner.y + cpt };
    let gi = group_index(t.group);
    let p = *map.layers[gi].texel_ref(h, texel);
    let own = own_sub(v, t.group, own_cells(v.own, tr), (cpt * cpt) as u32);
    (presence_in(p, t.mask, own), h)
}
