//! What a sub-action sees and what it returns. Pure data: no ECS access.

use stats::StatKind;
use bevy_ecs::entity::Entity;
use ln_core::{footprint_side, texel_centre, to_texel, IVec2, Layer, Vec2, TEXELS_PER_METRE};
use maps::{ColorMap, NutritionMap, WorldSize};
use pathfinding::Path;
use physics::MoveIntent;
use stats::{Bio, Stats};

use crate::bite::{Bite, SpawnRequest};
use crate::chain::{Order, Target};
use crate::plugin::ActionsConfig;
use crate::rates::ActionRates;

/// Everything a sub-action may read for one creature on one tick. Built by the chain from the
/// creature's own components. `me` is the creature (SpawnRequest needs it as parent); `world` is the
/// texel size of the world (clamping). Nothing here is written by a sub-action.
pub struct ActionInput<'a> {
    pub me: Entity,
    pub pos: Vec2,
    pub size: f32,
    pub layer: Layer,
    pub target: Option<Target>,
    pub stats: &'a Stats,
    pub bio: &'a Bio,
    pub rates: &'a ActionRates,
    pub cfg: &'a ActionsConfig,
    /// Sim seconds since this step was enabled.
    pub in_step: f32,
    /// The cancel token: force or cancel asked the running action to stop.
    pub cancel: bool,
    /// This tick is a tracking tick (every track_every ticks of the step).
    pub track_due: bool,
    pub path: &'a Path,
    pub food: &'a NutritionMap,
    pub color: &'a ColorMap,
    pub world: WorldSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailCode {
    /// The target is gone: an empty cell, or no target at all.
    Gone,
    NoPath,
    /// Attack's bite count ran out. Step time limits are skips, not failures.
    Timeout,
    Unreachable,
}

impl FailCode {
    /// Index into ActionsMetrics::fail.
    pub const fn index(self) -> usize {
        match self {
            FailCode::Gone => 0,
            FailCode::NoPath => 1,
            FailCode::Timeout => 2,
            FailCode::Unreachable => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Fail(FailCode),
    Canceled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Running,
    Success,
    Fail(FailCode),
    /// The step stopped because the cancel token is up.
    Canceled,
}

/// What one sub-action call returns. Every field defaults to "nothing to write".
#[derive(Clone, Copy, Debug)]
pub struct ActionOutput {
    pub state: StepState,
    /// None: leave as is. Speed 0: stop.
    pub move_to: Option<MoveIntent>,
    /// Sets PathRequest.goal (only when it differs).
    pub path_goal: Option<Vec2>,
    /// Per sim s, indexed by StatKind. Multiplied by DT by the runner.
    pub stat_rate: [f32; 7],
    /// Applied once (Toilet -100 for a drop).
    pub stat_once: [f32; 7],
    /// A signal, never a write to another entity.
    pub bite: Option<Bite>,
    pub spawn: Option<SpawnRequest>,
    /// Put at the front of the queue when the action ends (Attack then Eat).
    pub next: Option<Order>,
    /// The target moved to this position (tracking). The chain writes it into the running order.
    pub track_to: Option<Vec2>,
}

impl Default for ActionOutput {
    fn default() -> Self {
        Self {
            state: StepState::Running,
            move_to: None,
            path_goal: None,
            stat_rate: [0.0; 7],
            stat_once: [0.0; 7],
            bite: None,
            spawn: None,
            next: None,
            track_to: None,
        }
    }
}

impl ActionOutput {
    /// Standing still where the creature is.
    pub fn stop(i: &ActionInput) -> Self {
        Self {
            move_to: Some(stop_intent(i)),
            ..Self::default()
        }
    }

    /// Stopped by the cancel token: Canceled, standing still.
    pub fn canceled(i: &ActionInput) -> Self {
        Self {
            state: StepState::Canceled,
            ..Self::stop(i)
        }
    }
}

/// Moving cost per s: (satiety_move, energy_move) × (speed / max_speed)², subtracted from stat_rate.
pub fn add_move_cost(out: &mut ActionOutput, speed: f32, i: &ActionInput) {
    let r = if i.bio.max_speed > 0.0 { speed / i.bio.max_speed } else { 0.0 };
    out.stat_rate[StatKind::Satiety.index()] -= i.rates.satiety_move * r * r;
    out.stat_rate[StatKind::Energy.index()] -= i.rates.energy_move * r * r;
}

/// Standing-idle cost per s, subtracted from stat_rate.
pub fn add_idle_cost(stat_rate: &mut [f32; 7], r: &crate::rates::ActionRates) {
    stat_rate[StatKind::Satiety.index()] -= r.idle_satiety;
    stat_rate[StatKind::Energy.index()] -= r.idle_energy;
}

/// Speed 0 at the creature's own position.
pub fn stop_intent(i: &ActionInput) -> MoveIntent {
    MoveIntent {
        target: i.pos,
        speed: 0.0,
    }
}

/// Metres from the centre to the footprint edge, for the creature's size.
pub fn edge_m(size: f32) -> f32 {
    footprint_side(size) as f32 / (2.0 * TEXELS_PER_METRE)
}

/// The texel of a position, clamped into the world.
pub fn texel_of(ws: WorldSize, pos: Vec2) -> IVec2 {
    let t = to_texel(pos);
    IVec2::new(t.x.clamp(0, ws.w as i32 - 1), t.y.clamp(0, ws.h as i32 - 1))
}

/// Clamp a point into the world, in metres.
pub fn clamp_world(ws: WorldSize, p: Vec2) -> Vec2 {
    p.clamp(
        Vec2::ZERO,
        Vec2::new(ws.w as f32 / TEXELS_PER_METRE, ws.h as f32 / TEXELS_PER_METRE),
    )
}

/// The target's position for this tick, after tracking. On a tracking tick the nearest texel of the
/// target's colour within track_radius of its last position is looked for; a match moves the target
/// there (written to out.track_to). Nothing found, or no colour: the last position stays.
pub fn tracked(i: &ActionInput, out: &mut ActionOutput) -> Option<Vec2> {
    let t = i.target?;
    if i.track_due {
        if let Some(p) = track(i, t) {
            out.track_to = Some(p);
            return Some(p);
        }
    }
    Some(t.pos)
}

/// The centre of the nearest texel of the target's colour on its layer, within track_radius of its
/// last position. None when the mask is empty, when nothing matches, or when the nearest match is
/// the texel the target already stands on (its exact position then stays).
fn track(i: &ActionInput, t: Target) -> Option<Vec2> {
    if t.mask.is_empty() {
        return None;
    }
    let ws = i.world;
    let group = t.layer.group();
    let here = texel_of(ws, t.pos);
    let r = i.cfg.track_radius * TEXELS_PER_METRE;
    let rr = r.ceil() as i32;
    let mut best: Option<(f32, IVec2)> = None;
    for dy in -rr..=rr {
        for dx in -rr..=rr {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 > r * r {
                continue;
            }
            let (x, y) = (here.x + dx, here.y + dy);
            if x < 0 || y < 0 || x >= ws.w as i32 || y >= ws.h as i32 {
                continue;
            }
            if !i.color.level3_mask(group, IVec2::new(x, y)).contains_any(t.mask) {
                continue;
            }
            if best.is_none_or(|(b, _)| d2 < b) {
                best = Some((d2, IVec2::new(x, y)));
            }
        }
    }
    let (_, cell) = best?;
    if cell == here {
        return None;
    }
    Some(texel_centre(cell))
}
