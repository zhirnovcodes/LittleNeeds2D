//! Bite: one bite every bite_interval on the target cell, until the chain's rule ends it. The target is
//! tracked on a tracking tick (a moving victim keeps its colour).

use ln_core::DT;
use maps::{collision_of, CollisionLayer};
use ln_core::ColorMask;

use crate::bite::Bite;
use crate::chain::{Order, Target};
use crate::io::{edge_m, texel_of, tracked, ActionInput, ActionOutput, FailCode, StepState};
use crate::ids::EAT;
use stats::StatKind;

/// Holds still. Nothing is decided here: the bite is emitted on the cell and applied later.
pub fn enable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}

/// The bite rules (4.2). `attack` picks the Attack variant; its success hands Eat on the same cell to the front.
pub fn update(bites_left: &mut u8, done: &mut u8, next_in: &mut f32, attack: bool, i: &ActionInput) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let mut head = ActionOutput::default();
    let Some(t0) = i.target else {
        return ActionOutput { state: StepState::Fail(FailCode::Gone), ..ActionOutput::stop(i) };
    };
    let tp = tracked(i, &mut head).unwrap_or(t0.pos);
    let t = Target { pos: tp, ..t0 };
    let stop = ActionOutput { track_to: head.track_to, ..ActionOutput::stop(i) };
    if i.pos.distance(t.pos) > edge_m(i.size) + i.cfg.reach {
        return ActionOutput { state: StepState::Fail(FailCode::Unreachable), ..stop };
    }
    // Eat stops here at full Satiety, before looking at the food.
    if !attack && i.stats.get(StatKind::Satiety) >= i.cfg.full_satiety {
        return ActionOutput { state: StepState::Success, ..stop };
    }
    let cell = texel_of(i.world, t.pos);
    let (x, y) = (cell.x as u32, cell.y as u32);
    let cl: CollisionLayer = collision_of(t.layer.group());
    let food = i.food.level3(cl, ln_core::IVec2::new(x as i32, y as i32));
    let colour_gone = i.color.level3_mask(t.layer.group(), ln_core::IVec2::new(x as i32, y as i32)).is_empty();

    if *done == 0 {
        let empty = if attack { colour_gone } else { food <= 0.0 };
        if empty {
            return ActionOutput { state: StepState::Fail(FailCode::Gone), ..stop };
        }
    } else if attack {
        if colour_gone || food > 0.0 {
            // The food on that cell is Eat's target now: it has no colour to track.
            let next = Order { action: EAT, target: Some(Target { mask: ColorMask::EMPTY, ..t }) };
            return ActionOutput { state: StepState::Success, next: Some(next), ..stop };
        }
    } else if food <= 0.0 {
        return ActionOutput { state: StepState::Success, ..stop };
    }
    if *bites_left == 0 {
        let state = if attack { StepState::Fail(FailCode::Timeout) } else { StepState::Success };
        return ActionOutput { state, ..stop };
    }

    let mut out = stop;
    *next_in -= DT;
    if *next_in <= 0.0 {
        *next_in = i.rates.bite_interval;
        *done = done.saturating_add(1);
        *bites_left -= 1;
        out.bite = Some(Bite { cell, layer: cl, power: i.rates.bite_power, size: i.rates.bite_size });
        out.stat_once[StatKind::Energy.index()] -= i.rates.bite_energy;
        out.stat_once[StatKind::Toilet.index()] += i.rates.bite_toilet;
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
