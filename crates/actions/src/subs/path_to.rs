//! PathTo: ask pathfinding for a route to the target and follow it. The route is asked again when the
//! (tracked) target moved more than GOAL_TOL from the goal it was asked for.

use ln_core::Vec2;
use physics::MoveIntent;

use crate::io::{add_move_cost, edge_m, stop_intent, tracked, ActionInput, ActionOutput, FailCode, StepState};
use crate::subs::move_to::speed;
use crate::sub::Gait;

/// Sets the goal to the target. Without a target: Fail(Gone).
pub fn enable(i: &ActionInput) -> (Vec2, ActionOutput) {
    match i.target {
        Some(t) => (t.pos, ActionOutput { path_goal: Some(t.pos), ..ActionOutput::default() }),
        None => (i.pos, ActionOutput { state: StepState::Fail(FailCode::Gone), ..ActionOutput::default() }),
    }
}

/// A route counts for this point only when it was solved for a goal within this distance (metres).
/// It matches pathfinding's default replan_dist: a goal that moved less is not re-solved, so its route still counts.
/// The same distance asks for a new route when the target has moved this far.
const GOAL_TOL: f32 = 1.0;

/// Follows the route's current node at walk speed. Standing still while the route is queued.
/// A route solved for another goal (still Arrived or Failed from before) is ignored until it is re-solved.
pub fn update(point: &mut Vec2, i: &ActionInput) -> ActionOutput {
    use pathfinding::PathStatus;
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut head = ActionOutput::default();
    if let Some(p) = tracked(i, &mut head) {
        if p.distance(*point) > GOAL_TOL {
            *point = p;
            head.path_goal = Some(p);
        }
    }
    let point = *point;
    let stop = ActionOutput { move_to: Some(stop_intent(i)), ..head };
    let ours = i.path.goal.distance(point) <= GOAL_TOL;
    match i.path.status {
        PathStatus::Failed if ours => ActionOutput { state: StepState::Fail(FailCode::NoPath), ..stop },
        PathStatus::Arrived if ours => ActionOutput { state: StepState::Success, ..stop },
        _ if i.pos.distance(point) <= edge_m(i.size) + i.cfg.arrive => {
            ActionOutput { state: StepState::Success, ..stop }
        }
        _ => {
            let m = match i.path.current() {
                Some(n) => MoveIntent { target: n, speed: speed(Gait::Walk, i) },
                None => stop_intent(i),
            };
            let mut out = ActionOutput { move_to: Some(m), ..stop };
            add_move_cost(&mut out, m.speed, i);
            out
        }
    }
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
