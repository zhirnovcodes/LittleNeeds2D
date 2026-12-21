//! DropPoop: stand still for the set seconds, then send one Poop on Ground at the position and set Toilet back up by 100 (full = satisfied).

use ln_core::{Layer, DT};
use stats::StatKind;

use crate::bite::{SpawnKind, SpawnRequest};
use crate::io::{ActionInput, ActionOutput, StepState};

/// Tolerance for the float countdown, seconds.
const EPS: f32 = 1e-3;

pub fn update(left: &mut f32, i: &ActionInput) -> ActionOutput {
    let mut out = ActionOutput::stop(i);
    *left -= DT;
    if *left <= EPS {
        out.spawn = Some(SpawnRequest { kind: SpawnKind::Poop, parent: i.me, pos: i.pos, layer: Layer::Ground });
        out.stat_once[StatKind::Toilet.index()] = 100.0;
        out.stat_once[StatKind::Energy.index()] = -i.rates.poop_energy;
        out.state = StepState::Success;
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
