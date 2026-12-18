//! Requests, paths and the queue. queue_system files requests, solve_system solves up to the budget,
//! follow_system advances cursors and re-requests blocked or partial routes.

use std::collections::VecDeque;
use bevy_platform::time::Instant;

use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Changed, Commands, Local, Query, Res, ResMut};
use bevy_ecs::resource::Resource;

use ln_core::{in_slice, to_texel, Lod, SimTick, Transform2, Vec2, TEXELS_PER_METRE};
use lod::LodState;
use maps::CollisionLayer;

use crate::astar::{solve, Scratch};
use crate::grid::{line_clear, node_of, NavGrid};
use crate::plugin::{NavConfig, PathMetrics};
use crate::MAX_NODES;

/// A waypoint counts as reached within this distance, metres.
const ARRIVE_DIST: f32 = 0.15;

/// Ask for a route. Set or change it; the queue notices (Changed). Layer = the body's collision layer.
#[derive(Component, Clone, Copy)]
pub struct PathRequest {
    pub goal: Vec2,
    pub layer: CollisionLayer,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathStatus {
    Queued,
    Ready,
    Arrived,
    Failed,
}

/// The answer. Nodes are world positions in metres (node centres, the last is the exact goal
/// unless partial).
#[derive(Component, Clone)]
pub struct Path {
    pub nodes: ArrayVec<Vec2, MAX_NODES>,
    /// The node the body is heading for.
    pub cursor: u8,
    pub status: PathStatus,
    /// The goal this path was solved for.
    pub goal: Vec2,
    /// The route needed more than MAX_NODES nodes; re-requested when the last kept node is reached.
    pub partial: bool,
    /// The level of the first leg (the route level, or the finer level it was refined to).
    pub lod: Lod,
}

impl Path {
    /// A path with no nodes yet, waiting in the queue.
    pub fn queued(goal: Vec2) -> Self {
        Self {
            nodes: ArrayVec::new(),
            cursor: 0,
            status: PathStatus::Queued,
            goal,
            partial: false,
            lod: Lod::L3,
        }
    }

    /// The node to head for. None unless Ready.
    pub fn current(&self) -> Option<Vec2> {
        if self.status == PathStatus::Ready {
            self.nodes.get(self.cursor as usize).copied()
        } else {
            None
        }
    }
}

/// Entities waiting for a solve, in the order they were asked.
#[derive(Resource, Default)]
pub struct PathQueue {
    pub waiting: VecDeque<Entity>,
}

/// Changed PathRequests: new paths, goals moved past replan_dist, failed paths.
pub fn queue_system(
    cfg: Res<NavConfig>,
    mut queue: ResMut<PathQueue>,
    mut commands: Commands,
    mut q: Query<(Entity, &PathRequest, Option<&mut Path>), Changed<PathRequest>>,
) {
    for (e, req, path) in &mut q {
        match path {
            None => {
                commands.entity(e).insert(Path::queued(req.goal));
                queue.waiting.push_back(e);
            }
            Some(mut p) => {
                if p.status == PathStatus::Queued {
                    continue;
                }
                let moved = p.goal.distance(req.goal) > cfg.replan_dist;
                if moved || p.status == PathStatus::Failed {
                    p.status = PathStatus::Queued;
                    queue.waiting.push_back(e);
                }
            }
        }
    }
}

/// The level a body routes on from its size in cells (F-D1): the coarsest level whose node (cpt cells) is no larger
/// than the body. size_cells are the thresholds for L0, L1 and L2; smaller bodies route on L3.
pub fn size_level(size: f32, cfg: &NavConfig) -> Lod {
    if size >= cfg.size_cells[0] {
        Lod::L0
    } else if size >= cfg.size_cells[1] {
        Lod::L1
    } else if size >= cfg.size_cells[2] {
        Lod::L2
    } else {
        Lod::L3
    }
}

/// Where the refined first leg ends: the waypoint itself when the finer level's window holds it, else the last point of
/// the straight line to it that is inside the window. True when it is the waypoint. `start` is inside the window.
fn leg_end(st: &LodState, lod: Lod, start: Vec2, waypoint: Vec2) -> (Vec2, bool) {
    let r = st.window_rect(lod);
    let c = to_texel(waypoint);
    if r.contains(c.x, c.y) {
        return (waypoint, true);
    }
    // Half a cell inside the window's edges, in metres.
    let lo = (Vec2::new(r.x0 as f32, r.y0 as f32) + 0.5) / TEXELS_PER_METRE;
    let hi = (Vec2::new(r.x1 as f32, r.y1 as f32) - 0.5) / TEXELS_PER_METRE;
    let d = waypoint - start;
    let mut f = 1.0f32;
    for (s, d, lo, hi) in [(start.x, d.x, lo.x, hi.x), (start.y, d.y, lo.y, hi.y)] {
        if d > 0.0 {
            f = f.min((hi - s) / d);
        } else if d < 0.0 {
            f = f.min((lo - s) / d);
        }
    }
    (start + d * f.max(0.0), false)
}

/// Pops up to `budget` queued entities and solves them (F-D2). Route level = min(want, hi(start), hi(goal)), the coarser
/// of those (Lod 0 is the coarsest). If that is coarser than min(want, hi(start)), the first leg is solved again at the
/// finer level and replaces the first leg; the path is then partial.
pub fn solve_system(
    st: Res<LodState>,
    nav: Res<NavGrid>,
    cfg: Res<NavConfig>,
    mut queue: ResMut<PathQueue>,
    mut metrics: ResMut<PathMetrics>,
    mut scratch: Local<Scratch>,
    mut q: Query<(&Transform2, &PathRequest, &mut Path)>,
) {
    let t0 = Instant::now();
    metrics.solved_this_tick = 0;
    let mut budget = cfg.budget;
    while budget > 0 {
        let Some(e) = queue.waiting.pop_front() else {
            break;
        };
        let Ok((t, req, mut path)) = q.get_mut(e) else {
            continue;
        };
        if path.status != PathStatus::Queued {
            continue;
        }
        budget -= 1;
        let want = size_level(t.size, &cfg);
        let hs = st.hi_at(to_texel(t.pos));
        let hg = st.hi_at(to_texel(req.goal));
        let route = want.min(hs).min(hg);
        let layers = &nav.layers[req.layer as usize];
        let mut sol = solve(&layers[route.0 as usize], &st, &cfg, t.pos, req.goal, &mut scratch);
        let mut lod = route;
        let mut partial = sol.partial;
        let mut refined = false;
        let first = want.min(hs);
        if sol.status == PathStatus::Ready && route < first {
            let (leg_goal, reached) = leg_end(&st, first, t.pos, sol.nodes[0]);
            let leg = solve(&layers[first.0 as usize], &st, &cfg, t.pos, leg_goal, &mut scratch);
            if leg.status == PathStatus::Ready {
                // The leg replaces the first waypoint only if it goes all the way there.
                let skip = reached as usize;
                let mut nodes: ArrayVec<Vec2, MAX_NODES> = ArrayVec::new();
                for n in leg.nodes.iter().copied().chain(sol.nodes.iter().skip(skip).copied()) {
                    if nodes.try_push(n).is_err() {
                        break;
                    }
                }
                sol.nodes = nodes;
                sol.fast = false;
                lod = first;
                partial = true;
                refined = true;
            }
        }
        path.nodes = sol.nodes;
        path.cursor = 0;
        path.status = sol.status;
        path.goal = req.goal;
        path.partial = partial;
        path.lod = lod;

        metrics.solved_this_tick += 1;
        metrics.solves_per_level[lod.0 as usize] += 1;
        if refined {
            metrics.refined += 1;
        }
        metrics.max_expanded = metrics.max_expanded.max(sol.expanded);
        if sol.status == PathStatus::Failed {
            metrics.failed += 1;
        } else if sol.fast {
            metrics.fast_paths += 1;
        } else {
            metrics.astar += 1;
        }
    }
    metrics.queued = queue.waiting.len() as u32;
    metrics.solve_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Advances cursors, marks arrival, re-requests partial routes, and checks each path for walls on its current segment
/// once every check_every ticks (staggered by entity index). The walls are read at the path's level, or at the finest
/// level that both the body and its node have if that is coarser (a node outside a finer window is not a wall).
pub fn follow_system(
    cfg: Res<NavConfig>,
    tick: Res<SimTick>,
    st: Res<LodState>,
    nav: Res<NavGrid>,
    mut queue: ResMut<PathQueue>,
    mut q: Query<(Entity, &Transform2, &PathRequest, &mut Path)>,
) {
    for (e, t, req, mut p) in &mut q {
        if p.status != PathStatus::Ready {
            continue;
        }
        let mut c = p.cursor as usize;
        while c < p.nodes.len() && t.pos.distance(p.nodes[c]) <= ARRIVE_DIST {
            c += 1;
        }
        p.cursor = c as u8;
        if c == p.nodes.len() {
            if p.partial {
                p.status = PathStatus::Queued;
                queue.waiting.push_back(e);
            } else {
                p.status = PathStatus::Arrived;
            }
            continue;
        }
        if in_slice(e.index().index(), cfg.check_every.max(1), tick.0) {
            let lod = p.lod.min(st.hi_at(to_texel(t.pos))).min(st.hi_at(to_texel(p.nodes[c])));
            let layer = &nav.layers[req.layer as usize][lod.0 as usize];
            // Walls only: crowds raise cost but do not block.
            if !line_clear(layer, &st, node_of(t.pos, lod), node_of(p.nodes[c], lod), f32::INFINITY) {
                p.status = PathStatus::Queued;
                queue.waiting.push_back(e);
            }
        }
    }
}
