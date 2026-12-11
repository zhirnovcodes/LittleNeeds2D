//! Sleep: stand still and gain Energy until the target. The gain is scaled by Comfort.

use stats::StatKind;

use crate::io::{ActionInput, ActionOutput, StepState};

pub fn update(until_energy: f32, i: &ActionInput) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut out = ActionOutput::stop(i);
    if i.stats.get(StatKind::Energy) >= until_energy {
        out.state = StepState::Success;
    } else {
        let comfort = i.stats.get(StatKind::Comfort);
        out.stat_rate[StatKind::Energy.index()] = i.rates.sleep_gain * (0.5 + comfort / 100.0);
        out.stat_rate[StatKind::Satiety.index()] = -i.rates.sleep_satiety;
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
