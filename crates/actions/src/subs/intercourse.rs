//! Intercourse: stand still and gain Social until the target.
//! Later (DNA step): the actor's DNA is also sprayed onto the target cell. Not implemented here.

use stats::StatKind;

use crate::io::{ActionInput, ActionOutput, StepState};

pub fn update(until_social: f32, i: &ActionInput) -> ActionOutput {
    let mut out = ActionOutput::stop(i);
    if i.stats.get(StatKind::Social) >= until_social {
        out.state = StepState::Success;
    } else {
        out.stat_rate[StatKind::Social.index()] = i.rates.social_gain;
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
