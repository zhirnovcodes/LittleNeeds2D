//! solve(): straight-line fast path, A* over the nav layer, then shortening to at most MAX_NODES.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use arrayvec::ArrayVec;
use ln_core::{IVec2, Vec2};

use crate::grid::{line_clear, node_centre, node_of, NavLayer};
use crate::plugin::NavConfig;
use crate::request::PathStatus;
use crate::MAX_NODES;

const SQRT2: f32 = std::f32::consts::SQRT_2;
const DIRS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

#[derive(Clone, Copy, PartialEq)]
struct Open {
    f: f32,
    i: u32,
}

impl Eq for Open {}

impl Ord for Open {
    // Min-heap on f; ties by index so the order is stable.
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f).then_with(|| o.i.cmp(&self.i))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// Reused between requests: g-scores, parents, closed flags, open heap.
#[derive(Default)]
pub struct Scratch {
    g: Vec<f32>,
    parent: Vec<u32>,
    closed: Vec<bool>,
    open: BinaryHeap<Open>,
}

impl Scratch {
    fn reset(&mut self, n: usize) {
        if self.g.len() != n {
            self.g = vec![f32::INFINITY; n];
            self.parent = vec![0; n];
            self.closed = vec![false; n];
        } else {
            self.g.fill(f32::INFINITY);
            self.closed.fill(false);
        }
        self.open.clear();
    }
}

pub struct Solution {
    pub status: PathStatus,
    pub nodes: ArrayVec<Vec2, MAX_NODES>,
    pub partial: bool,
    pub fast: bool,
    pub expanded: u32,
}

fn octile(a: IVec2, b: IVec2) -> f32 {
    let dx = (a.x - b.x).abs() as f32;
    let dy = (a.y - b.y).abs() as f32;
    dx.max(dy) + (SQRT2 - 1.0) * dx.min(dy)
}

/// Route from `start` to `goal` (metres) on one layer.
pub fn solve(nav: &NavLayer, cfg: &NavConfig, start: Vec2, goal: Vec2, scratch: &mut Scratch) -> Solution {
    let failed = |expanded: u32| Solution {
        status: PathStatus::Failed,
        nodes: ArrayVec::new(),
        partial: false,
        fast: false,
        expanded,
    };
    let sn = node_of(start);
    let gn = node_of(goal);
    if !nav.in_bounds(sn.x, sn.y) || nav.blocked(gn.x, gn.y) {
        return failed(0);
    }

    if line_clear(nav, sn, gn, cfg.fast_path_cost) {
        let mut nodes = ArrayVec::new();
        nodes.push(goal);
        return Solution {
            status: PathStatus::Ready,
            nodes,
            partial: false,
            fast: true,
            expanded: 0,
        };
    }

    scratch.reset((nav.w * nav.h) as usize);
    let si = nav.idx(sn.x, sn.y);
    let gi = nav.idx(gn.x, gn.y);
    scratch.g[si] = 0.0;
    scratch.open.push(Open {
        f: octile(sn, gn),
        i: si as u32,
    });

    let w = nav.w as usize;
    let mut expanded = 0u32;
    let mut found = false;
    while let Some(Open { i, .. }) = scratch.open.pop() {
        let i = i as usize;
        if scratch.closed[i] {
            continue;
        }
        scratch.closed[i] = true;
        expanded += 1;
        if i == gi {
            found = true;
            break;
        }
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        for (dx, dy) in DIRS {
            let (nx, ny) = (x + dx, y + dy);
            if nav.blocked(nx, ny) {
                continue;
            }
            let diag = dx != 0 && dy != 0;
            if diag && (nav.blocked(x + dx, y) || nav.blocked(x, y + dy)) {
                continue;
            }
            let ni = nav.idx(nx, ny);
            if scratch.closed[ni] {
                continue;
            }
            let step = if diag { SQRT2 } else { 1.0 };
            let ng = scratch.g[i] + step * 0.5 * (nav.cost[i] + nav.cost[ni]);
            if ng < scratch.g[ni] {
                scratch.g[ni] = ng;
                scratch.parent[ni] = i as u32;
                scratch.open.push(Open {
                    f: ng + octile(IVec2::new(nx, ny), gn),
                    i: ni as u32,
                });
            }
        }
    }
    if !found {
        return failed(expanded);
    }

    // Reconstruct start..goal as node coordinates.
    let node_at = |i: usize| IVec2::new((i % w) as i32, (i / w) as i32);
    let mut seq = Vec::new();
    let mut c = gi;
    loop {
        seq.push(node_at(c));
        if c == si {
            break;
        }
        c = scratch.parent[c] as usize;
    }
    seq.reverse();

    // Shorten: from each waypoint jump to the farthest later node on a clear line. Stop once
    // more than MAX_NODES waypoints are known: the rest is re-requested later.
    let last = seq.len() - 1;
    let mut waypoints: Vec<IVec2> = Vec::new();
    let mut i = 0;
    while i < last && waypoints.len() <= MAX_NODES {
        let mut j = last;
        while j > i + 1 && !line_clear(nav, seq[i], seq[j], cfg.fast_path_cost) {
            j -= 1;
        }
        waypoints.push(seq[j]);
        i = j;
    }

    let partial = waypoints.len() > MAX_NODES;
    let mut nodes: ArrayVec<Vec2, MAX_NODES> = ArrayVec::new();
    for n in waypoints.iter().take(MAX_NODES) {
        nodes.push(node_centre(*n));
    }
    if !partial {
        if let Some(last_node) = nodes.last_mut() {
            *last_node = goal;
        }
    }
    Solution {
        status: PathStatus::Ready,
        nodes,
        partial,
        fast: false,
        expanded,
    }
}
