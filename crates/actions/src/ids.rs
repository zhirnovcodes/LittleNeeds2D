//! Action ids and the template table. WANDER (0) is core's id; the rest are owned here.

use arrayvec::ArrayVec;
use ln_core::ActionId;

use crate::plugin::ActionsConfig;
use crate::sub::{Gait, Goal, Sub};
use crate::subs::drift::Drift;
use crate::chain::{MAX_STEPS};

pub const IDLE: ActionId = ActionId(1);
pub const EAT: ActionId = ActionId(2);
pub const ATTACK: ActionId = ActionId(3);
pub const FLEE: ActionId = ActionId(4);
pub const REST: ActionId = ActionId(5);
pub const SOCIALIZE: ActionId = ActionId(6);
pub const TOILET: ActionId = ActionId(7);
pub const SLEEP: ActionId = ActionId(8);

/// Ids 0 to 8: the length of ActionsMetrics::running.
pub const COUNT: usize = 9;

/// Bites an Eat may take before it gives up (Fail Timeout). It normally ends earlier: no food left, or full.
pub const EAT_BITES: u8 = 255;
/// Bites an Attack may land before it gives up (Fail Timeout).
pub const ATTACK_BITES: u8 = 255;
/// Energy an action sleeps to, and Social an action socialises to.
pub const REST_TO: f32 = 90.0;
pub const INTERCOURSE_TO: f32 = 90.0;
/// Seconds a poop drop waits standing still.
pub const DROP_S: f32 = 1.0;

/// The steps of an action. Unknown ids are Idle.
pub fn template(id: ActionId, c: &ActionsConfig) -> ArrayVec<Sub, MAX_STEPS> {
    let mut v: ArrayVec<Sub, MAX_STEPS> = ArrayVec::new();
    match id {
        ActionId(0) => {
            v.push(Sub::MoveTo { goal: Goal::Random { radius: c.wander_radius }, gait: Gait::Walk, point: ln_core::Vec2::ZERO });
        }
        EAT => {
            v.push(Sub::PathTo { point: ln_core::Vec2::ZERO });
            v.push(Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: ln_core::Vec2::ZERO });
            v.push(Sub::Bite { bites_left: EAT_BITES, done: 0, next_in: 0.0, attack: false });
        }
        ATTACK => {
            v.push(Sub::MoveTo { goal: Goal::Target, gait: Gait::Run, point: ln_core::Vec2::ZERO });
            v.push(Sub::Bite { bites_left: ATTACK_BITES, done: 0, next_in: 0.0, attack: true });
        }
        FLEE => {
            v.push(Sub::MoveTo { goal: Goal::Away { dist: c.flee_dist }, gait: Gait::Run, point: ln_core::Vec2::ZERO });
        }
        REST => {
            v.push(Sub::PathTo { point: ln_core::Vec2::ZERO });
            v.push(Sub::Sleep { until_energy: REST_TO });
        }
        SOCIALIZE => {
            // A route first, like Eat: a partner seen past a rock is reached around it, not swum into.
            v.push(Sub::PathTo { point: ln_core::Vec2::ZERO });
            v.push(Sub::MoveTo { goal: Goal::Target, gait: Gait::Walk, point: ln_core::Vec2::ZERO });
            v.push(Sub::Intercourse { until_social: INTERCOURSE_TO, next_spray: 0.0, drift: Drift::NEW });
        }
        TOILET => {
            v.push(Sub::DropPoop { left: DROP_S });
        }
        SLEEP => {
            v.push(Sub::Sleep { until_energy: REST_TO });
        }
        _ => {
            v.push(Sub::Idle { left: None, drift: Drift::NEW });
        }
    }
    v
}
