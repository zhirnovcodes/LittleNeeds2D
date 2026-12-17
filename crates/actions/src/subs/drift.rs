//! Drift: the slow milling of a creature that stands about (Idle, Intercourse). It walks at idle_speed × its walk
//! speed to a random point within idle_radius of where the step started, stops there for a random idle_pause, then
//! picks the next point; a point it cannot reach in time is given up. idle_radius 0 or idle_speed 0 stands still.

use std::f32::consts::TAU;

use ln_core::{SimRng, Vec2, DT};
use physics::MoveIntent;

use crate::io::{add_move_cost, clamp_world, ActionInput, ActionOutput};

/// Metres: a drift point counts as reached inside this distance.
const ARRIVE: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drift {
    /// The position the step started at: every point is picked around it.
    pub anchor: Vec2,
    pub point: Vec2,
    /// Seconds left standing before the next point.
    pub pause: f32,
    /// Seconds of walking left to reach the point: a blocked creature gives up on it (twice the walk time, plus one).
    pub left: f32,
}

impl Drift {
    pub const NEW: Drift = Drift { anchor: Vec2::ZERO, point: Vec2::ZERO, pause: 0.0, left: 0.0 };

    /// Anchors at the current position and stands for part of a pause first, so a group does not set off together.
    pub fn enable(&mut self, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
        self.anchor = i.pos;
        self.point = i.pos;
        self.pause = rng.range_f32(0.0, i.cfg.idle_pause.1.max(0.0));
        self.left = self.pause;
        ActionOutput::stop(i)
    }

    /// One tick: stand while the pause runs, pick a new point on arrival, else walk slowly to the point (paying the
    /// move cost of that speed). The caller adds its own stat rates.
    pub fn step(&mut self, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
        let c = i.cfg;
        let speed = c.idle_speed * i.rates.walk_frac * i.bio.max_speed;
        if c.idle_radius <= 0.0 || speed <= 0.0 {
            return ActionOutput::stop(i);
        }
        if self.pause > 0.0 {
            self.pause -= DT;
            return ActionOutput::stop(i);
        }
        self.left -= DT;
        if i.pos.distance(self.point) <= ARRIVE || self.left <= 0.0 {
            let (lo, hi) = c.idle_pause;
            self.pause = if hi > lo { rng.range_f32(lo.max(0.0), hi) } else { lo.max(0.0) };
            // sqrt: uniform over the disc, not bunched at the centre.
            let r = c.idle_radius * rng.next_f32().sqrt();
            self.point = clamp_world(i.world, self.anchor + Vec2::from_angle(rng.range_f32(0.0, TAU)) * r);
            self.left = 2.0 * i.pos.distance(self.point) / speed + 1.0;
            return ActionOutput::stop(i);
        }
        let mut out = ActionOutput { move_to: Some(MoveIntent { target: self.point, speed }), ..ActionOutput::default() };
        add_move_cost(&mut out, speed, i);
        out
    }
}
