//! Idle: stand about, milling slowly around where the step started (Drift). With a time it ends by itself; with
//! None it stays until something is ordered. Standing pays the idle cost, walking the move cost of its speed.

use ln_core::{SimRng, DT};

use crate::io::{add_idle_cost, ActionInput, ActionOutput, StepState};
use crate::subs::drift::Drift;

const EPS: f32 = 1e-3;

pub fn update(left: &mut Option<f32>, drift: &mut Drift, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut out = drift.step(i, rng);
    if out.move_to.is_none_or(|m| m.speed == 0.0) {
        add_idle_cost(&mut out.stat_rate, i.rates);
    }
    if let Some(l) = left {
        *l -= DT;
        if *l <= EPS {
            out.state = StepState::Success;
        }
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
