//! MoveTo: walk or run to a point. Goal Target (the target, tracked), Random (wander) or Away (flee).

use std::f32::consts::{PI, TAU};

use ln_core::{SimRng, Vec2};

use crate::io::{add_move_cost, clamp_world, edge_m, stop_intent, texel_of, tracked, ActionInput, ActionOutput, FailCode, StepState};
use crate::sub::{Gait, Goal};
use physics::MoveIntent;

/// Candidates for the Away goal: 8 across a cone of +-60 degrees.
const AWAY_CANDIDATES: usize = 8;
const AWAY_CONE_DEG: f32 = 60.0;

pub fn speed(gait: Gait, i: &ActionInput) -> f32 {
    match gait {
        Gait::Walk => i.rates.walk_frac * i.bio.max_speed,
        Gait::Run => i.bio.max_speed,
    }
}

/// Fixes the point. Returns (point, output with the first move).
/// A Target goal with no target, or an Away goal with no target, fails with Gone.
pub fn enable(goal: Goal, gait: Gait, i: &ActionInput, rng: &mut SimRng) -> (Vec2, ActionOutput) {
    let mut out = ActionOutput::default();
    let point = match goal {
        Goal::Target => match i.target {
            Some(t) => t.pos,
            None => {
                out.state = StepState::Fail(FailCode::Gone);
                i.pos
            }
        },
        Goal::Random { radius } => {
            let a = rng.range_f32(0.0, TAU);
            let r = rng.range_f32(0.0, radius);
            clamp_world(i.world, i.pos + Vec2::from_angle(a) * r)
        }
        Goal::Away { dist } => match i.target {
            Some(t) => away_point(i, t.pos, dist),
            None => {
                out.state = StepState::Fail(FailCode::Gone);
                i.pos
            }
        },
    };
    let v = speed(gait, i);
    out.move_to = Some(MoveIntent { target: point, speed: v });
    (point, out)
}

/// The best of 8 candidates at `dist` in a cone away from `from`. Score: distance from `from`, plus
/// cover_bonus × total presence / 15 at the candidate's finest level on this layer's group.
fn away_point(i: &ActionInput, from: Vec2, dist: f32) -> Vec2 {
    let mut dir = (i.pos - from).normalize_or_zero();
    if dir == Vec2::ZERO {
        dir = Vec2::X;
    }
    let base = dir.y.atan2(dir.x);
    let group = i.layer.group();
    let mut best: Option<(f32, Vec2)> = None;
    for k in 0..AWAY_CANDIDATES {
        let step = 2.0 * AWAY_CONE_DEG / (AWAY_CANDIDATES - 1) as f32;
        let off = (-AWAY_CONE_DEG + k as f32 * step) * PI / 180.0;
        let p = clamp_world(i.world, i.pos + Vec2::from_angle(base + off) * dist);
        let t = texel_of(i.world, p);
        // Cover is the presence of any colour at the cell's finest level: thin cover counts less.
        let cover = i.color.at(i.st, group, t).in_range(ln_core::ColorMask::ALL) as f32 / 15.0;
        let score = p.distance(from) + i.cfg.cover_bonus * cover;
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, p));
        }
    }
    best.map(|(_, p)| p).unwrap_or(i.pos)
}

/// Walks to the point; for Goal::Target the point is the target's position, tracked every track_every ticks.
pub fn update(goal: Goal, gait: Gait, point: &mut Vec2, i: &ActionInput) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut out = ActionOutput::default();
    if goal == Goal::Target {
        if let Some(p) = tracked(i, &mut out) {
            *point = p;
        }
    }
    if i.pos.distance(*point) <= edge_m(i.size) + i.cfg.arrive {
        out.state = StepState::Success;
        out.move_to = Some(stop_intent(i));
        return out;
    }
    let v = speed(gait, i);
    out.move_to = Some(MoveIntent { target: *point, speed: v });
    add_move_cost(&mut out, v, i);
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
