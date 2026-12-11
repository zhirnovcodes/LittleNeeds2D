//! Idle: stand still. With a time it ends by itself; with None it stands until something is ordered.

use ln_core::DT;

use crate::io::{add_idle_cost, ActionInput, ActionOutput, StepState};

const EPS: f32 = 1e-3;

pub fn update(left: &mut Option<f32>, i: &ActionInput) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut out = ActionOutput::stop(i);
    add_idle_cost(&mut out.stat_rate, i.rates);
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
