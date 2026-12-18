//! The nav grid: one cost and one wall flag per node, per collision layer. Refreshed in row slices.

use bevy_platform::time::Instant;

use bevy_ecs::resource::Resource;
use bevy_ecs::system::{Res, ResMut};
use ln_core::{in_slice, to_texel, IVec2, SimTick, Vec2, TEXELS_PER_METRE};
use maps::{DensityMap, WorldSize};

use crate::plugin::{NavConfig, PathMetrics};
use crate::NODE;

/// Row-major nodes of one collision layer. Outside the grid is the bank: blocked.
#[derive(Clone, Debug)]
pub struct NavLayer {
    pub w: u32,
    pub h: u32,
    pub cost: Vec<f32>,
    pub wall: Vec<bool>,
}

impl NavLayer {
    pub fn new(w: u32, h: u32) -> Self {
        let n = (w * h) as usize;
        Self {
            w,
            h,
            cost: vec![1.0; n],
            wall: vec![false; n],
        }
    }

    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.w && (y as u32) < self.h
    }

    /// Index of an in-bounds node.
    #[inline]
    pub fn idx(&self, x: i32, y: i32) -> usize {
        debug_assert!(self.in_bounds(x, y));
        (y as u32 * self.w + x as u32) as usize
    }

    /// Wall or bank.
    #[inline]
    pub fn blocked(&self, x: i32, y: i32) -> bool {
        !self.in_bounds(x, y) || self.wall[self.idx(x, y)]
    }
}

#[derive(Resource)]
pub struct NavGrid {
    pub layers: [NavLayer; 2],
}

impl NavGrid {
    pub fn new(ws: WorldSize) -> Self {
        let (w, h) = (ws.w / NODE, ws.h / NODE);
        Self {
            layers: [NavLayer::new(w, h), NavLayer::new(w, h)],
        }
    }
}

/// Node containing a world position (metres). May be outside the grid.
pub fn node_of(pos: Vec2) -> IVec2 {
    let t = to_texel(pos);
    let n = NODE as i32;
    IVec2::new(t.x.div_euclid(n), t.y.div_euclid(n))
}

/// Centre of a node, in metres.
pub fn node_centre(n: IVec2) -> Vec2 {
    let s = NODE as f32;
    Vec2::new(
        (n.x as f32 * s + s / 2.0) / TEXELS_PER_METRE,
        (n.y as f32 * s + s / 2.0) / TEXELS_PER_METRE,
    )
}

/// Clear line from `a` to `b`: Bresenham over the nodes after `a`, up to and including `b`.
/// A node is not clear if it is a wall or bank, or costs more than `cost_limit`. A diagonal
/// step is not clear if either orthogonal neighbour is a wall. `a` itself is never checked:
/// a body standing in a crowd must still be able to leave.
pub fn line_clear(nav: &NavLayer, a: IVec2, b: IVec2, cost_limit: f32) -> bool {
    let dx = (b.x - a.x).abs();
    let dy = -(b.y - a.y).abs();
    let sx = if a.x < b.x { 1 } else { -1 };
    let sy = if a.y < b.y { 1 } else { -1 };
    let (mut x, mut y) = (a.x, a.y);
    let mut err = dx + dy;
    while (x, y) != (b.x, b.y) {
        let e2 = 2 * err;
        let step_x = e2 >= dy;
        let step_y = e2 <= dx;
        if step_x {
            err += dy;
        }
        if step_y {
            err += dx;
        }
        if step_x && step_y && (nav.blocked(x + sx, y) || nav.blocked(x, y + sy)) {
            return false;
        }
        if step_x {
            x += sx;
        }
        if step_y {
            y += sy;
        }
        if nav.blocked(x, y) || nav.cost[nav.idx(x, y)] > cost_limit {
            return false;
        }
    }
    true
}

/// Refreshes the rows with `row % nav_every == tick % nav_every`. Each node reads its 16 texels
/// and writes only itself. cost = 1 + mean density; wall = max density >= block_density.
pub fn build_nav_system(
    cfg: Res<NavConfig>,
    tick: Res<SimTick>,
    dens: Res<DensityMap>,
    mut nav: ResMut<NavGrid>,
    mut metrics: ResMut<PathMetrics>,
) {
    let t0 = Instant::now();
    let every = cfg.nav_every.max(1);
    let count = (NODE * NODE) as f32;
    for (li, nl) in nav.layers.iter_mut().enumerate() {
        let src = &dens.layers[li];
        for ny in 0..nl.h {
            if !in_slice(ny, every, tick.0) {
                continue;
            }
            for nx in 0..nl.w {
                let (mut sum, mut peak) = (0.0f32, 0.0f32);
                for ty in 0..NODE {
                    for tx in 0..NODE {
                        let v = *src.texel_ref(ln_core::Lod::L3, ln_core::IVec2::new((nx * NODE + tx) as i32, (ny * NODE + ty) as i32));
                        sum += v;
                        peak = peak.max(v);
                    }
                }
                let i = nl.idx(nx as i32, ny as i32);
                nl.cost[i] = 1.0 + sum / count;
                nl.wall[i] = peak >= cfg.block_density;
            }
        }
    }
    metrics.nav_ms = t0.elapsed().as_secs_f64() * 1000.0;
}
