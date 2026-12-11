//! Requests, paths and the queue. queue_system files requests, solve_system solves up to the budget,
//! follow_system advances cursors and re-requests blocked or partial routes.

use std::collections::VecDeque;
use bevy_platform::time::Instant;

use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Changed, Commands, Local, Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use ln_core::{in_slice, SimTick, Transform2, Vec2};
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

/// Pops up to `budget` queued entities and solves them. Despawned or no-longer-queued entries are
/// skipped without using budget.
pub fn solve_system(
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
        let sol = solve(&nav.layers[req.layer as usize], &cfg, t.pos, req.goal, &mut scratch);
        path.nodes = sol.nodes;
        path.cursor = 0;
        path.status = sol.status;
        path.goal = req.goal;
        path.partial = sol.partial;

        metrics.solved_this_tick += 1;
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

/// Advances cursors, marks arrival, re-requests partial routes, and checks each path for walls on
/// its current segment once every check_every ticks (staggered by entity index).
pub fn follow_system(
    cfg: Res<NavConfig>,
    tick: Res<SimTick>,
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
            let layer = &nav.layers[req.layer as usize];
            // Walls only: crowds raise cost but do not block.
            if !line_clear(layer, node_of(t.pos), node_of(p.nodes[c]), f32::INFINITY) {
                p.status = PathStatus::Queued;
                queue.waiting.push_back(e);
            }
        }
    }
}
