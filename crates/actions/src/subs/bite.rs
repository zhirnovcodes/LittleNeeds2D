//! Bite: one bite every bite_interval on the target cell, until the chain's rule ends it. The target is
//! tracked on a tracking tick (a moving victim keeps its colour). An Attack's bite hurts by hit_factor (A-D1);
//! an Eat bite takes food and hurts nobody (A-D2).

use ln_core::{ColorMask, Layer, DT};
use maps::{collision_of, CollisionLayer};

use crate::bite::{hit_factor, Bite};
use crate::chain::{Order, Target};
use crate::ids::EAT;
use crate::io::{add_move_cost, colour_gone, edge_m, search, target_presence, texel_of, tracked, ActionInput, ActionOutput, FailCode, StepState};
use physics::MoveIntent;
use stats::StatKind;

/// Holds still. Nothing is decided here: the bite is emitted on the cell and applied later.
pub fn enable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}

/// The Health a bite of this creature does to the target: power x hit_factor for an Attack.
fn hurt_of(i: &ActionInput, t: &Target, attack: bool) -> f32 {
    if !attack {
        return 0.0;
    }
    let n = i.st.hi_at(texel_of(i.world, t.pos)).cells_per_texel();
    let n2 = n * n;
    let hit = if t.mask.is_empty() {
        hit_factor(15, n2, i.rates.bite_size)
    } else {
        hit_factor(target_presence(i, t).0, n2, i.rates.bite_size)
    };
    i.rates.bite_power * hit
}

/// The bite rules (4.2). An Attack succeeds when the target no longer has the prey's colour, an Eat when it no longer has
/// food (or the creature is full); time never makes a success. Prey that slips out of reach is followed up to track_radius;
/// step_time.bite seconds without a bite end the attack. `attack` picks the Attack variant; its success hands Eat on the same cell to the front.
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
    let gap = i.pos.distance(t.pos) - edge_m(i.size) - i.cfg.reach;
    let follow = attack && gap > 0.0;
    if gap > if attack { i.cfg.track_radius } else { 0.0 } {
        return ActionOutput { state: StepState::Fail(FailCode::Unreachable), ..stop };
    }
    // Eat stops here at full Satiety, before looking at the food.
    if !attack && i.stats.get(StatKind::Satiety) >= i.cfg.full_satiety {
        return ActionOutput { state: StepState::Success, ..stop };
    }
    let cell = texel_of(i.world, t.pos);
    let cl: CollisionLayer = collision_of(t.layer.group());
    let food = i.food.read(i.st, cl, cell);
    let gone = colour_gone(i, &t);
    // A corpse sinks: the meal is on the lower layer, whatever layer the prey swam on.
    let eat_next = |t: Target| Order { action: EAT, target: Some(Target { layer: Layer::Ground, mask: ColorMask::EMPTY, ..t }) };

    if *done == 0 {
        let empty = if attack { gone } else { food <= 0.0 };
        if empty {
            return ActionOutput { state: StepState::Fail(FailCode::Gone), ..stop };
        }
    } else if attack {
        if t.mask.is_empty() {
            // A target without a colour ends at the first sign of none, or of food (v0).
            if gone || food > 0.0 {
                return ActionOutput { state: StepState::Success, next: Some(eat_next(t)), ..stop };
            }
        } else if gone {
            // The prey's colour left the cell: look once more, now. Found: follow it, still Running (the reach check
            // applies on later ticks). Not found: the attack is over, and Eat comes next on the same cell.
            return match search(i, t) {
                Some(p) => ActionOutput { track_to: Some(p), ..ActionOutput::stop(i) },
                None => ActionOutput { state: StepState::Success, next: Some(eat_next(t)), ..stop },
            };
        }
    } else if food <= 0.0 {
        return ActionOutput { state: StepState::Success, ..stop };
    }
    if *bites_left == 0 {
        return ActionOutput { state: StepState::Fail(FailCode::Timeout), ..stop };
    }

    let mut out = stop;
    *next_in -= DT;
    if follow {
        // next_in runs below 0 while no bite is possible: that is the time without one.
        if *next_in <= -i.cfg.step_time.bite {
            return ActionOutput { state: StepState::Fail(FailCode::Unreachable), ..out };
        }
        out.move_to = Some(MoveIntent { target: t.pos, speed: i.bio.max_speed });
        add_move_cost(&mut out, i.bio.max_speed, i);
        return out;
    }
    if *next_in <= 0.0 {
        *next_in = i.rates.bite_interval;
        *done = done.saturating_add(1);
        *bites_left -= 1;
        let hurt = hurt_of(i, &t, attack);
        out.bite = Some(Bite { cell, layer: cl, size: i.rates.bite_size, power: i.rates.bite_power, hurt });
        out.stat_once[StatKind::Energy.index()] -= i.rates.bite_energy;
        out.stat_once[StatKind::Toilet.index()] += i.rates.bite_toilet;
    }
    out
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}
