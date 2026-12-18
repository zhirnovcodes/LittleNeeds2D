//! Push-out per level (2.3) and the coverage of a body's square at one level (2.4).
//! Every level works in its own texels: a level-k texel is cpt(k)^2 cells and holds the same density unit as a cell.

use bevy_ecs::prelude::{Res, ResMut};
use bevy_tasks::{ComputeTaskPool, ParallelSliceMut, TaskPool};
use ln_core::{IVec2, Lod, TexRect, Vec2, WorldSize, TEXELS_PER_METRE};
use lod::LodState;
use maps::{CollisionLayer, DensityMap, PushOutMap};

use crate::config::PhysicsConfig;
use crate::plugin::PhysicsMetrics;

/// The cell at a texel's corner (a texel of level k lies inside one zone, so its corner decides its level).
fn corner_cell(lod: Lod, t: IVec2) -> IVec2 {
    t * lod.cells_per_texel() as i32
}

/// The cell at a texel's centre (for the gradient samples).
fn centre_cell(lod: Lod, t: IVec2) -> IVec2 {
    let n = lod.cells_per_texel() as i32;
    t * n + IVec2::splat(n / 2)
}

/// Texel rows per parallel task.
const ROWS_PER_TASK: usize = 16;

/// The texels of level k whose own cells and whose four neighbours' cells all have level k: their gradient reads only
/// this level's texture.
fn inner_texels(st: &LodState, k: Lod) -> TexRect {
    let r = st.has_rect(k);
    let n = k.cells_per_texel() as i32;
    let up = |v: i32| (v + n - 1).div_euclid(n);
    TexRect { x0: up(r.x0) + 1, y0: up(r.y0) + 1, x1: r.x1.div_euclid(n) - 1, y1: r.y1.div_euclid(n) - 1 }
}

/// Push-out at one level (2.3), blocks of rows in parallel: each texel writes only itself. d = density sampled at the
/// texel's centre cell (a neighbour with a coarser hi reads its hi), outside the world bank_density. The gradient is per
/// cell: divided by cpt(k), so the push has the same units at every level. Inner texels read the texture row by row; only
/// the border of the level's area looks up each neighbour's level. Returns the largest density seen.
pub fn push_out_level(st: &LodState, cfg: &PhysicsConfig, density: &DensityMap, push: &mut PushOutMap, k: Lod) -> f32 {
    let side = st.texels(k).as_ivec2();
    if !st.levels[k.0 as usize].active || side.x == 0 || side.y == 0 {
        return 0.0;
    }
    let pool = ComputeTaskPool::get_or_init(TaskPool::new);
    let width = side.x as usize;
    let half = 0.5 / k.cells_per_texel() as f32;
    let origin = st.window_origin_texel(k);
    let inner = inner_texels(st, k);
    let mut max_density = 0.0f32;
    for c in 0..2 {
        let d = &density.layers[c];
        let tex = d.level(k);
        let read = |t: IVec2| -> f32 { d.sample(st, k, centre_cell(k, t)).map_or(cfg.bank_density, |(v, _)| v) };
        // The world texel of a slot is the one inside the window (slots wrap).
        let world_x = |col: usize| origin.x + (col as i32 - origin.x).rem_euclid(side.x);
        let row_of = |y: i32| {
            let r = y.rem_euclid(side.y) as usize * width;
            &tex[r..r + width]
        };
        let border = |out: &mut [f32; 3], t: IVec2| -> f32 {
            if !st.has(k, corner_cell(k, t)) {
                return 0.0;
            }
            let Some((here, _)) = d.sample(st, k, centre_cell(k, t)) else { return 0.0 };
            let gx = (read(t + IVec2::X) - read(t - IVec2::X)) * half;
            let gy = (read(t + IVec2::Y) - read(t - IVec2::Y)) * half;
            *out = [-gx, -gy, (gx * gx + gy * gy).sqrt()];
            here
        };
        let task_max = push.layers[c].level_mut(k).par_chunk_map_mut(pool, width * ROWS_PER_TASK, |task, block| {
            let mut max = 0.0f32;
            for (i, out) in block.chunks_mut(width).enumerate() {
                let y = origin.y + ((task * ROWS_PER_TASK + i) as i32 - origin.y).rem_euclid(side.y);
                let inner_row = y >= inner.y0 && y < inner.y1 && inner.x0 < inner.x1;
                let mut col = 0;
                while col < width {
                    let x = world_x(col);
                    // Slots 0 and width - 1 have a neighbour on the other side of the texture.
                    if !inner_row || col == 0 || col == width - 1 || x < inner.x0 || x >= inner.x1 {
                        max = max.max(border(&mut out[col], IVec2::new(x, y)));
                        col += 1;
                        continue;
                    }
                    // The run of inner texels up to the last slot, the seam of the window or the end of the area.
                    let n = (width - 1 - col).min((origin.x + side.x - x) as usize).min((inner.x1 - x) as usize);
                    let (mid, above, below) = (&row_of(y)[col - 1..col + n + 1], &row_of(y - 1)[col..col + n], &row_of(y + 1)[col..col + n]);
                    for (((o, m), a), b) in out[col..col + n].iter_mut().zip(mid.windows(3)).zip(above).zip(below) {
                        let gx = (m[2] - m[0]) * half;
                        let gy = (b - a) * half;
                        *o = [-gx, -gy, (gx * gx + gy * gy).sqrt()];
                        max = max.max(m[1]);
                    }
                    col += n;
                }
            }
            max
        });
        max_density = task_max.into_iter().fold(max_density, f32::max);
    }
    max_density
}

/// Every tick: push-out for every active level. Serial over the levels, parallel over blocks of texel rows.
/// Texels whose cells have a finer level than k are computed too, so a body of any size on a zone border reads
/// computed push under its whole footprint.
pub fn push_out_system(
    cfg: Res<PhysicsConfig>,
    st: Res<LodState>,
    density: Res<DensityMap>,
    mut push: ResMut<PushOutMap>,
    mut m: ResMut<PhysicsMetrics>,
) {
    let t0 = bevy_platform::time::Instant::now();
    let mut max_density = 0.0f32;
    for k in Lod::ALL {
        max_density = max_density.max(push_out_level(&st, &cfg, &density, &mut push, k));
    }
    m.max_density = max_density;
    m.push_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Reads the push of the texel at a cell: the cell's level is min(want, hi). None outside the world.
fn push_at(push: &PushOutMap, st: &LodState, cl: CollisionLayer, lod: Lod, t: IVec2) -> [f32; 3] {
    push.layers[cl as usize].sample(st, lod, corner_cell(lod, t)).map_or([0.0; 3], |(p, _)| p)
}

/// Area-weighted average push (dx, dy) under a body's square at its own level (cov.lod), in density-gradient units.
pub fn sample_push_at(push: &PushOutMap, st: &LodState, cl: CollisionLayer, cov: Coverage) -> Vec2 {
    let (mut s, mut wsum) = (Vec2::ZERO, 0.0f32);
    for (x, y, w) in cov.cells() {
        let p = push_at(push, st, cl, cov.lod, IVec2::new(x, y));
        s += Vec2::new(p[0], p[1]) * w;
        wsum += w;
    }
    if wsum > 0.0 { s / wsum } else { Vec2::ZERO }
}

/// Average push (dx, dy) over a clipped footprint of level-3 cells (the v0 reader, LOD off).
pub fn sample_push(push: &PushOutMap, cl: CollisionLayer, fp: TexRect) -> Vec2 {
    let n = fp.w().max(0) * fp.h().max(0);
    if n == 0 {
        return Vec2::ZERO;
    }
    let g = &push.layers[cl as usize];
    let mut s = Vec2::ZERO;
    for (x, y) in fp.cells() {
        let p = *g.texel_ref(Lod::L3, IVec2::new(x, y));
        s.x += p[0];
        s.y += p[1];
    }
    s / n as f32
}

/// Area-weighted mean density under a body's square at its own level (cov.lod).
pub fn mean_density_at(density: &DensityMap, st: &LodState, cl: CollisionLayer, cov: Coverage) -> f32 {
    let (mut s, mut wsum) = (0.0f32, 0.0f32);
    for (x, y, w) in cov.cells() {
        let v = density.layers[cl as usize].sample(st, cov.lod, corner_cell(cov.lod, IVec2::new(x, y))).map_or(0.0, |(v, _)| v);
        s += v * w;
        wsum += w;
    }
    if wsum > 0.0 { s / wsum } else { 0.0 }
}

/// The square a body covers, in texels of one level (2.4). Side = max(size, 1 cell) / cpt(k) texels, centred on the
/// position. Texels on the edges are covered only partly, and the same area weights add density and read the push, so
/// both are continuous in position. Its own density cancels exactly (same square both ways).
#[derive(Clone, Copy, Debug)]
pub struct Coverage {
    lo: Vec2,
    hi: Vec2,
    centre: Vec2,
    half: f32,
    /// Narrower than one texel of this level: the profile is 1 everywhere.
    narrow: bool,
    /// The level whose texels this square is in.
    pub lod: Lod,
    /// Texels of this level touched, clipped to the world.
    pub rect: TexRect,
}

impl Coverage {
    /// `size` is in cells (Transform2.size), `pos` in metres.
    pub fn new(pos: Vec2, size: f32, lod: Lod, ws: WorldSize) -> Self {
        let cpt = lod.cells_per_texel() as f32;
        let cells = if size.is_finite() { size.max(1.0) } else { 1.0 };
        let side = cells / cpt;
        let c = pos * TEXELS_PER_METRE / cpt;
        let lo = c - Vec2::splat(side * 0.5);
        let hi = c + Vec2::splat(side * 0.5);
        let tw = (ws.w >> lod.shift()) as i32;
        let th = (ws.h >> lod.shift()) as i32;
        let rect = TexRect {
            x0: (lo.x.floor() as i32).max(0),
            y0: (lo.y.floor() as i32).max(0),
            x1: (hi.x.ceil() as i32).min(tw),
            y1: (hi.y.ceil() as i32).min(th),
        };
        Self { lo, hi, centre: c, half: side * 0.5, narrow: cells < cpt, lod, rect }
    }

    /// Covered share of texel (x, y), 0..1.
    #[inline]
    pub fn weight(&self, x: i32, y: i32) -> f32 {
        let wx = ((x + 1) as f32).min(self.hi.x) - (x as f32).max(self.lo.x);
        let wy = ((y + 1) as f32).min(self.hi.y) - (y as f32).max(self.lo.y);
        wx.max(0.0) * wy.max(0.0)
    }

    /// The pyramid profile at texel (x, y): 1 at the centre, falling linearly to edge_share at the square's edge (square
    /// distance in this level's texels). 1 when the body is narrower than one texel.
    #[inline]
    pub fn shape(&self, x: i32, y: i32, edge_share: f32) -> f32 {
        if self.narrow {
            return 1.0;
        }
        let e = edge_share.clamp(0.0, 1.0);
        let d = (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - self.centre).abs().max_element();
        let t = if self.half > 0.0 { (d / self.half).min(1.0) } else { 0.0 };
        1.0 - (1.0 - e) * t
    }

    /// Share of the body's density deposited on texel (x, y): covered area times the profile.
    #[inline]
    pub fn deposit(&self, x: i32, y: i32, edge_share: f32) -> f32 {
        self.weight(x, y) * self.shape(x, y, edge_share)
    }

    /// The weighted mean of the body's own deposit under its own square, per unit of density.
    pub fn self_share(&self, edge_share: f32) -> f32 {
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for (x, y) in self.rect.cells() {
            let w = self.weight(x, y);
            a += w * self.deposit(x, y, edge_share);
            b += w;
        }
        if b > 0.0 { a / b } else { 0.0 }
    }

    /// Every touched texel with its weight.
    pub fn cells(self) -> impl Iterator<Item = (i32, i32, f32)> {
        self.rect.cells().map(move |(x, y)| (x, y, self.weight(x, y)))
    }
}
