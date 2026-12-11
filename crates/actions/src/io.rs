//! What a sub-action sees and what it returns. Pure data: no ECS access.

use stats::StatKind;
use bevy_ecs::entity::Entity;
use ln_core::{footprint_side, to_texel, IVec2, Layer, Vec2, TEXELS_PER_METRE};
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
