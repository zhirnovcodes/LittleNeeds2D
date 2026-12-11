use bevy_ecs::component::Component;
use serde::{Deserialize, Serialize};

/// Per creature, from DNA. A creature without it uses NeedAiConfig.cancel_margin.
#[derive(Component, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct NeedAiParams {
    pub cancel_margin: f32,
}

/// Added by the plugin. The priority of the running action is the needs score it was ordered with,
/// refreshed on every re-score that picks the same action. Follow-ups the chain pushes itself
/// (Attack then Eat) inherit it.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct NeedAiState {
    pub priority: f32,
    /// SimTick when the running action was ordered (or last forced).
    pub ordered_tick: u64,
}
