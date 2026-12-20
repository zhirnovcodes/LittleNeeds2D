//! The sub-action enum. Each variant carries only its own data; enable, update and disable dispatch to subs/.

use ln_core::{SimRng, Vec2};

use crate::io::{ActionInput, ActionOutput};
use crate::plugin::StepTime;
use crate::subs::drift::Drift;
use crate::subs::{bite, drop_poop, idle, intercourse, move_to, path_to, sleep};

/// Number of sub-action kinds: the length of the per-kind skip counts.
pub const SUB_KINDS: usize = 7;

/// Where a MoveTo goes. Fixed to a point on enable (Target follows the tracked target).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    /// The order's target.
    Target,
    /// A random point within radius of the creature (Wander).
    Random { radius: f32 },
    /// A point dist away, in a cone pointing away from the target (Flee).
    Away { dist: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gait {
    /// walk_frac × max_speed.
    Walk,
    /// max_speed.
    Run,
}

#[derive(Clone, Copy, Debug)]
pub enum Sub {
    MoveTo { goal: Goal, gait: Gait, point: Vec2 },
    PathTo { point: Vec2 },
    Bite { bites_left: u8, done: u8, next_in: f32, attack: bool },
    Sleep { until_energy: f32 },
    /// Mill about (Drift) and gain Social; while Social >= spray_social, a DNA spray is tried every spray_every s.
    /// next_spray counts down to the next spray (0 on enable).
    Intercourse { until_social: f32, next_spray: f32, drift: Drift },
    /// Seconds standing still before the drop.
    DropPoop { left: f32 },
    /// Mill about (Drift). None: until something else is ordered.
    Idle { left: Option<f32>, drift: Drift },
}

impl Sub {
    /// Index into the skip counts: MoveTo 0, PathTo 1, Bite 2, Sleep 3, Intercourse 4, DropPoop 5, Idle 6.
    pub fn index(&self) -> usize {
        match self {
            Sub::MoveTo { .. } => 0,
            Sub::PathTo { .. } => 1,
            Sub::Bite { .. } => 2,
            Sub::Sleep { .. } => 3,
            Sub::Intercourse { .. } => 4,
            Sub::DropPoop { .. } => 5,
            Sub::Idle { .. } => 6,
        }
    }

    /// Sim seconds this sub-action may run before its step is skipped (ActionsConfig.step_time). Bite is never skipped: it
    /// ends by its own rules, and a skipped last step would count as a success.
    pub fn time_limit(&self, t: &StepTime) -> f32 {
        match self {
            Sub::MoveTo { .. } => t.move_to,
            Sub::PathTo { .. } => t.path_to,
            Sub::Bite { .. } => f32::INFINITY,
            Sub::Sleep { .. } => t.sleep,
            Sub::Intercourse { .. } => t.intercourse,
            Sub::DropPoop { .. } => t.drop_poop,
            Sub::Idle { .. } => t.idle,
        }
    }

    pub fn enable(&mut self, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
        match self {
            Sub::MoveTo { goal, gait, point } => {
                let (p, out) = move_to::enable(*goal, *gait, i, rng);
                *point = p;
                out
            }
            Sub::PathTo { point } => {
                let (p, out) = path_to::enable(i);
                *point = p;
                out
            }
            Sub::Bite { next_in, .. } => {
                *next_in = 0.0;
                bite::enable(i)
            }
            Sub::Intercourse { next_spray, drift, .. } => {
                *next_spray = 0.0;
                drift.enable(i, rng)
            }
            Sub::Idle { drift, .. } => drift.enable(i, rng),
            Sub::Sleep { .. } | Sub::DropPoop { .. } => ActionOutput::stop(i),
        }
    }

    pub fn update(&mut self, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
        match self {
            Sub::MoveTo { goal, gait, point } => move_to::update(*goal, *gait, point, i),
            Sub::PathTo { point } => path_to::update(point, i),
            Sub::Bite { bites_left, done, next_in, attack } => bite::update(bites_left, done, next_in, *attack, i),
            Sub::Sleep { until_energy } => sleep::update(*until_energy, i),
            Sub::Intercourse { until_social, next_spray, drift } => intercourse::update(*until_social, next_spray, drift, i, rng),
            Sub::DropPoop { left } => drop_poop::update(left, i),
            Sub::Idle { left, drift } => idle::update(left, drift, i, rng),
        }
    }

    pub fn disable(&mut self, i: &ActionInput) -> ActionOutput {
        match self {
            Sub::MoveTo { .. } => move_to::disable(i),
            Sub::PathTo { .. } => path_to::disable(i),
            Sub::Bite { .. } => bite::disable(i),
            Sub::Sleep { .. } => sleep::disable(i),
            Sub::Intercourse { .. } => intercourse::disable(i),
            Sub::DropPoop { .. } => drop_poop::disable(i),
            Sub::Idle { .. } => idle::disable(i),
        }
    }
}
