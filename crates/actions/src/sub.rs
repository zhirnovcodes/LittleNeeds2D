//! The sub-action enum. Each variant carries only its own data; enable, update and disable dispatch to subs/.

use ln_core::{SimRng, Vec2};

use crate::io::{ActionInput, ActionOutput};
use crate::subs::{bite, drop_poop, idle, intercourse, move_to, path_to, sleep};

/// Where a MoveTo goes. Fixed to a point on enable.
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
    MoveTo { goal: Goal, gait: Gait, point: Vec2, timeout: f32 },
    PathTo { point: Vec2 },
    Bite { bites_left: u8, done: u8, next_in: f32, attack: bool },
    Sleep { until_energy: f32 },
    /// Stand still and gain Social (later: spray the actor's DNA onto the target cell).
    Intercourse { until_social: f32 },
    /// Seconds standing still before the drop.
    DropPoop { left: f32 },
    /// None: until something else is ordered.
    Idle { left: Option<f32> },
}

impl Sub {
    pub fn enable(&mut self, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
        match self {
            Sub::MoveTo { goal, gait, point, timeout } => {
                let (p, t, out) = move_to::enable(*goal, *gait, i, rng);
                *point = p;
                *timeout = t;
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
            Sub::Sleep { .. } | Sub::Intercourse { .. } | Sub::DropPoop { .. } | Sub::Idle { .. } => ActionOutput::stop(i),
        }
    }

    pub fn update(&mut self, i: &ActionInput) -> ActionOutput {
        match self {
            Sub::MoveTo { gait, point, timeout, .. } => move_to::update(*point, *gait, *timeout, i),
            Sub::PathTo { point } => path_to::update(*point, i),
            Sub::Bite { bites_left, done, next_in, attack } => bite::update(bites_left, done, next_in, *attack, i),
            Sub::Sleep { until_energy } => sleep::update(*until_energy, i),
            Sub::Intercourse { until_social } => intercourse::update(*until_social, i),
            Sub::DropPoop { left } => drop_poop::update(left, i),
            Sub::Idle { left } => idle::update(left, i),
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
