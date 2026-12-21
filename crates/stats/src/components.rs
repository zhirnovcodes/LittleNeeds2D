use arrayvec::ArrayVec;
use bevy_ecs::entity::Entity;
use bevy_ecs::component::Component;
use ln_core::Curve;
use serde::{Deserialize, Serialize};

/// Index 0..7 into Stats.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum StatKind {
    Satiety,
    Energy,
    Safety,
    Health,
    Comfort,
    Social,
    Toilet,
}

impl StatKind {
    pub const fn index(self) -> usize {
        self as usize
    }
}

fn clamp_stat(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 100.0)
    }
}

/// Seven values, each clamped to 0..=100. An array so needs and actions can index by StatKind.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stats(pub [f32; 7]);

impl Stats {
    pub fn get(&self, k: StatKind) -> f32 {
        self.0[k.index()]
    }

    pub fn set(&mut self, k: StatKind, v: f32) {
        self.0[k.index()] = clamp_stat(v);
    }

    pub fn add(&mut self, k: StatKind, d: f32) {
        let i = k.index();
        self.0[i] = clamp_stat(self.0[i] + d);
    }
}

/// Eating one bite: Satiety += food, Toilet -= rates.toilet_per_bite × bio.metabolism (100 = empty bowel, 0 = must go).
pub fn on_bite(s: &mut Stats, r: &StatRates, b: &Bio, food: f32) {
    s.add(StatKind::Satiety, food);
    s.add(StatKind::Toilet, -r.toilet_per_bite * b.metabolism);
}

/// The entity that holds this creature's DNA. Set when the creature is built, never changed.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnaRef(pub Entity);

/// Per species (from DNA). Rates and chances per sim second.
#[derive(Component, Clone, Debug, Serialize, Deserialize)]
pub struct StatRates {
    /// Per s towards the target when danger shrinks.
    pub safety_recover: f32,
    /// Per s, always (0 for solitary species).
    pub social_decay: f32,
    /// Per s: how fast Toilet falls (like the other stats, 100 = satisfied, 0 = must go).
    pub toilet_fill: f32,
    pub toilet_per_bite: f32,
    /// Per s while Satiety and Energy > 50.
    pub health_regen: f32,
    /// Satiety threshold for death rolls.
    pub starve_below: f32,
    /// Satiety -> death chance per s (y 0..=1).
    pub starve_curve: Curve,
    /// Social threshold for Communication.
    pub lonely_below: f32,
    /// Per s, males only.
    pub lonely_health_loss: f32,
}

/// Bio characteristics. Speeds are read by actions; metabolism and recovery by stats. Ageing changes them in v0.1.
#[derive(Component, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Bio {
    /// m/s.
    pub max_speed: f32,
    /// Multiplies the Toilet fall per s and per bite.
    pub metabolism: f32,
    /// Multiplies health regen.
    pub recovery: f32,
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Sex {
    Male,
    Female,
}

/// One danger: an index into the creature's VisionResult.hits (the vision targets).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DangerFlag {
    pub target: u8,
    /// Safety drop at 0 m.
    pub value: f32,
    /// Metres where the weight is 0.
    pub atten: f32,
}

#[derive(Component, Clone, Debug, Default)]
pub struct Dangers(pub ArrayVec<DangerFlag, 4>);

/// Added by the plugin. `dead` is set the moment Died is sent, so it is sent once even before Dead lands.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct StatsState {
    pub dead: bool,
}

/// Inserted with Died. Every stat system skips Dead creatures.
#[derive(Component, Clone, Copy, Debug)]
pub struct Dead;
