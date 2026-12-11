//! MoveTo: walk or run to a point. Goal Target (the target), Random (wander) or Away (flee).

use std::f32::consts::{PI, TAU};

use ln_core::{SimRng, Vec2};

use crate::io::{add_move_cost, clamp_world, edge_m, stop_intent, texel_of, ActionInput, ActionOutput, FailCode, StepState};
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

/// Fixes the point and the timeout. Returns (point, timeout, output with the first move).
/// A Target goal with no target, or an Away goal with no target, fails with Gone.
pub fn enable(goal: Goal, gait: Gait, i: &ActionInput, rng: &mut SimRng) -> (Vec2, f32, ActionOutput) {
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
    let d = i.pos.distance(point);
    let timeout = if v > 0.0 { 2.0 * d / v + 2.0 } else { 2.0 };
    out.move_to = Some(MoveIntent { target: point, speed: v });
    (point, timeout, out)
}

/// The best of 8 candidates at `dist` in a cone away from `from`. Score: distance from `from`, plus
/// cover_bonus when grass covers the candidate's texel on this layer's group.
fn away_point(i: &ActionInput, from: Vec2, dist: f32) -> Vec2 {
    let mut dir = (i.pos - from).normalize_or_zero();
    if dir == Vec2::ZERO {
        dir = Vec2::X;
    }
    let base = dir.y.atan2(dir.x);
    let grass = i.layer.group().grass();
    let mut best: Option<(f32, Vec2)> = None;
    for k in 0..AWAY_CANDIDATES {
        let step = 2.0 * AWAY_CONE_DEG / (AWAY_CANDIDATES - 1) as f32;
        let off = (-AWAY_CONE_DEG + k as f32 * step) * PI / 180.0;
        let p = clamp_world(i.world, i.pos + Vec2::from_angle(base + off) * dist);
        let t = texel_of(i.world, p);
        let covered = !i.color.layer(grass).mask.get(t.x as u32, t.y as u32).is_empty();
        let score = p.distance(from) + if covered { i.cfg.cover_bonus } else { 0.0 };
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, p));
        }
    }
    best.map(|(_, p)| p).unwrap_or(i.pos)
}

pub fn update(point: Vec2, gait: Gait, timeout: f32, i: &ActionInput) -> ActionOutput {
    if i.pos.distance(point) <= edge_m(i.size) + i.cfg.arrive {
        return ActionOutput { state: StepState::Success, move_to: Some(stop_intent(i)), ..ActionOutput::default() };
    }
    if i.in_step >= timeout {
        return ActionOutput { state: StepState::Fail(FailCode::Timeout), move_to: Some(stop_intent(i)), ..ActionOutput::default() };
    }
    let v = speed(gait, i);
    let mut out = ActionOutput { move_to: Some(MoveIntent { target: point, speed: v }), ..ActionOutput::default() };
    add_move_cost(&mut out, v, i);
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
