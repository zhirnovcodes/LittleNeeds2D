//! The nav grid (3.1): one NavLevel per level per collision layer. A level-k node is one level-k texel (cpt(k) cells per
//! side). Nodes are stored like LodTex (world node -> slot by rem_euclid), and refreshed in row slices.

use bevy_ecs::message::MessageReader;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::{Res, ResMut};
use bevy_platform::time::Instant;
use ln_core::{in_slice, to_texel, IVec2, Lod, SimTick, TexRect, Vec2};
use lod::{ChunksExposed, LodState};
use maps::DensityMap;
use ln_core::TEXELS_PER_METRE;
use bevy_math::UVec2;

use crate::plugin::{NavConfig, PathMetrics};

/// One level's nodes for one collision layer. `side` is the node count per axis of the level's window (LOD off: the
/// world in nodes of this level). Outside the window is the bank: blocked.
#[derive(Clone, Debug)]
pub struct NavLevel {
    pub lod: Lod,
    pub side: UVec2,
    pub cost: Box<[f32]>,
    pub wall: Box<[bool]>,
}

impl NavLevel {
    pub fn new(lod: Lod) -> Self {
        Self { lod, side: UVec2::ZERO, cost: Box::new([]), wall: Box::new([]) }
    }

    /// The node window in this level's node coordinates (= texels). Empty when the level is inactive.
    pub fn window(&self, st: &LodState) -> TexRect {
        let shift = self.lod.shift();
        if !st.enabled {
            return TexRect { x0: 0, y0: 0, x1: st.world.w as i32 >> shift, y1: st.world.h as i32 >> shift };
        }
        let r = st.window_rect(self.lod);
        if r.is_empty() {
            return TexRect::default();
        }
        TexRect { x0: r.x0 >> shift, y0: r.y0 >> shift, x1: r.x1 >> shift, y1: r.y1 >> shift }
    }

    /// False for every node until build_nav_system has allocated the level.
    pub fn covers(&self, st: &LodState, node: IVec2) -> bool {
        !self.cost.is_empty() && self.window(st).contains(node.x, node.y)
    }

    /// Slot of a world node (wrapped modulo the side). Only valid when the level is allocated.
    #[inline]
    pub fn slot(&self, node: IVec2) -> usize {
        let (sx, sy) = (self.side.x as i32, self.side.y as i32);
        (node.y.rem_euclid(sy) * sx + node.x.rem_euclid(sx)) as usize
    }

    #[inline]
    pub fn cost_at(&self, node: IVec2) -> f32 {
        self.cost[self.slot(node)]
    }

    /// Wall, outside the window, or not allocated yet.
    #[inline]
    pub fn blocked(&self, st: &LodState, node: IVec2) -> bool {
        !self.covers(st, node) || self.wall[self.slot(node)]
    }
}

/// [collision layer][L0..L3].
#[derive(Resource)]
pub struct NavGrid {
    pub layers: [[NavLevel; 4]; 2],
    /// The LodState generation the nodes were allocated for.
    pub generation: u32,
}

impl NavGrid {
    pub fn new() -> Self {
        Self { layers: [Lod::ALL.map(NavLevel::new), Lod::ALL.map(NavLevel::new)], generation: u32::MAX }
    }
}

impl Default for NavGrid {
    fn default() -> Self {
        Self::new()
    }
}

/// The level's node side as LodState lays it out: the window in nodes (LOD on) or the world in nodes (LOD off).
fn wanted_side(st: &LodState, lod: Lod) -> UVec2 {
    if st.enabled { st.texels(lod) } else { UVec2::new(st.world.w >> lod.shift(), st.world.h >> lod.shift()) }
}

/// Node containing a world position (metres) at a level. May be outside the grid.
pub fn node_of(pos: Vec2, lod: Lod) -> IVec2 {
    lod.texel_of(to_texel(pos))
}

/// Centre of a node at a level, in metres.
pub fn node_centre(n: IVec2, lod: Lod) -> Vec2 {
    let cpt = lod.cells_per_texel() as f32;
    Vec2::new((n.x as f32 * cpt + cpt / 2.0) / TEXELS_PER_METRE, (n.y as f32 * cpt + cpt / 2.0) / TEXELS_PER_METRE)
}

/// Clear line from `a` to `b` on one level: Bresenham over the nodes after `a`, up to and including `b`.
/// A node is not clear if it is blocked or costs more than `cost_limit`. A diagonal step is not clear if either
/// orthogonal neighbour is blocked. `a` itself is never checked.
pub fn line_clear(nav: &NavLevel, st: &LodState, a: IVec2, b: IVec2, cost_limit: f32) -> bool {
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
        if step_x && step_y && (nav.blocked(st, IVec2::new(x + sx, y)) || nav.blocked(st, IVec2::new(x, y + sy))) {
            return false;
        }
        if step_x {
            x += sx;
        }
        if step_y {
            y += sy;
        }
        let n = IVec2::new(x, y);
        if nav.blocked(st, n) || nav.cost_at(n) > cost_limit {
            return false;
        }
    }
    true
}

/// Node values of one node at one level (3.1). LOD on: the density texel at the node's level (sample clamps to the
/// cell's hi, so a coarser hi copies its texel). LOD off: the level-3 cells under the node (mean, max).
fn node_value(st: &LodState, dens: &DensityMap, cl: usize, lod: Lod, node: IVec2, block: f32) -> (f32, bool) {
    let g = &dens.layers[cl];
    if st.enabled {
        let cell = IVec2::new(node.x << lod.shift(), node.y << lod.shift());
        let v = g.sample(st, lod, cell).map_or(0.0, |(v, _)| v);
        return (1.0 + v, v >= block);
    }
    let cpt = lod.cells_per_texel() as i32;
    let (mut sum, mut peak) = (0.0f32, 0.0f32);
    for ty in 0..cpt {
        for tx in 0..cpt {
            let v = *g.texel_ref(Lod::L3, IVec2::new(node.x * cpt + tx, node.y * cpt + ty));
            sum += v;
            peak = peak.max(v);
        }
    }
    (1.0 + sum / (cpt * cpt) as f32, peak >= block)
}

/// Every tick: (re)allocates the levels that changed, refreshes the rows on in_slice(row, nav_every, tick) for every
/// active level, and rebuilds the nodes of every ChunksExposed window entry (same tick, before solving).
pub fn build_nav_system(
    cfg: Res<NavConfig>,
    tick: Res<SimTick>,
    st: Res<LodState>,
    dens: Res<DensityMap>,
    mut nav: ResMut<NavGrid>,
    mut exposed: MessageReader<ChunksExposed>,
    mut metrics: ResMut<PathMetrics>,
) {
    let t0 = Instant::now();
    let every = cfg.nav_every.max(1);
    let full = nav.generation != st.generation;
    nav.generation = st.generation;
    let msgs: Vec<ChunksExposed> = exposed.read().copied().collect();
    for cl in 0..2 {
        for lod in Lod::ALL {
            let k = lod.0 as usize;
            let want = wanted_side(&st, lod);
            let nl = &mut nav.layers[cl][k];
            let realloc = nl.side != want;
            if realloc {
                nl.side = want;
                let n = (want.x * want.y) as usize;
                nl.cost = vec![1.0f32; n].into_boxed_slice();
                nl.wall = vec![false; n].into_boxed_slice();
            }
            if st.enabled && !st.levels[k].active {
                continue;
            }
            let win = nl.window(&st);
            if win.is_empty() {
                continue;
            }
            let shift = lod.shift();
            if realloc || full {
                for ny in win.y0..win.y1 {
                    for nx in win.x0..win.x1 {
                        let (c, w) = node_value(&st, &dens, cl, lod, IVec2::new(nx, ny), cfg.block_density);
                        let i = nl.slot(IVec2::new(nx, ny));
                        nl.cost[i] = c;
                        nl.wall[i] = w;
                    }
                }
                continue;
            }
            for m in msgs.iter().filter(|m| m.lod == lod) {
                let r = TexRect { x0: m.rect.x0 >> shift, y0: m.rect.y0 >> shift, x1: m.rect.x1 >> shift, y1: m.rect.y1 >> shift };
                let r = TexRect { x0: r.x0.max(win.x0), y0: r.y0.max(win.y0), x1: r.x1.min(win.x1), y1: r.y1.min(win.y1) };
                for ny in r.y0..r.y1 {
                    for nx in r.x0..r.x1 {
                        let (c, w) = node_value(&st, &dens, cl, lod, IVec2::new(nx, ny), cfg.block_density);
                        let i = nl.slot(IVec2::new(nx, ny));
                        nl.cost[i] = c;
                        nl.wall[i] = w;
                    }
                }
            }
            for ny in win.y0..win.y1 {
                if !in_slice((ny - win.y0) as u32, every, tick.0) {
                    continue;
                }
                for nx in win.x0..win.x1 {
                    let (c, w) = node_value(&st, &dens, cl, lod, IVec2::new(nx, ny), cfg.block_density);
                    let i = nl.slot(IVec2::new(nx, ny));
                    nl.cost[i] = c;
                    nl.wall[i] = w;
                }
            }
        }
    }
    metrics.nav_ms = t0.elapsed().as_secs_f64() * 1000.0;
}
