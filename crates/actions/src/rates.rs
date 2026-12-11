//! Per-species action rates. Read from DNA later (dna); tests and hosts set them by hand.

use bevy_ecs::component::Component;
use serde::{Deserialize, Serialize};

/// Per-species action rates. Every sub-action pays its own stat costs (per sim s, or once per event).
#[derive(Component, Clone, Debug, Serialize, Deserialize)]
pub struct ActionRates {
    /// Share of max_speed used by Walk.
    pub walk_frac: f32,
    /// MoveTo and PathTo: Satiety and Energy lost per s at max speed, scaled by (speed / max_speed)².
    pub satiety_move: f32,
    pub energy_move: f32,
    /// Idle, and an empty chain: Satiety and Energy lost per s.
    pub idle_satiety: f32,
    pub idle_energy: f32,
    /// Sleep: Satiety lost per s.
    pub sleep_satiety: f32,
    /// Bite: Energy lost and Toilet gained per bite.
    pub bite_energy: f32,
    pub bite_toilet: f32,
    /// DropPoop: Energy lost once, at the drop.
    pub poop_energy: f32,
    /// Energy gained per s while asleep, before the Comfort factor (0.5 + Comfort / 100).
    pub sleep_gain: f32,
    /// Social gained per s during Intercourse.
    pub social_gain: f32,
    /// Health lost per bite from a body fully inside the bite; also the max nutrition per bite.
    pub bite_power: f32,
    /// Texels per side of the bite square (odd): 1 for a minnow, 3 for a pike.
    pub bite_size: u8,
    /// Seconds between bites.
    pub bite_interval: f32,
    /// Intercourse sprays DNA only while Social >= this. 0 = never (females).
    pub spray_social: f32,
    /// Seconds between two DNA sprays while Social >= spray_social.
    pub spray_every: f32,
}

impl Default for ActionRates {
    fn default() -> Self {
        Self {
            walk_frac: 0.4,
            satiety_move: 0.2,
            energy_move: 0.15,
            idle_satiety: 0.03,
            idle_energy: 0.01,
            sleep_satiety: 0.03,
            bite_energy: 0.3,
            bite_toilet: 2.0,
            poop_energy: 1.0,
            sleep_gain: 12.0,
            social_gain: 6.0,
            bite_power: 20.0,
            bite_size: 1,
            bite_interval: 0.5,
            spray_social: 0.0,
            spray_every: 2.0,
        }
    }
}
