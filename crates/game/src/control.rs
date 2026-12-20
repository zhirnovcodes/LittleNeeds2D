//! The speed and pause handlers, and the Layer slider. The page's commands and the headless tests call the same functions.
//! Speed is written to core's SimSpeed (for Bevy's clock) and to sim's SimSettings.speed (which sim's apply_speed
//! copies to the virtual clock every frame).

use ln_core::{SimControl, SimSpeed};
use sim::lifecycle::SimSettings;

/// A speed button: sets SimSpeed and SimSettings.speed to the same factor.
pub fn press_speed(speed: SimSpeed, sim_speed: &mut SimSpeed, settings: &mut SimSettings) {
    *sim_speed = speed;
    settings.speed = speed.factor();
}

/// The speed `d` places after this one in SimSpeed::ALL, stopping at the ends.
pub fn speed_by(speed: SimSpeed, d: i32) -> SimSpeed {
    let i = SimSpeed::ALL.iter().position(|s| *s == speed).unwrap_or(0) as i32;
    SimSpeed::ALL[i.saturating_add(d).clamp(0, SimSpeed::ALL.len() as i32 - 1) as usize]
}

/// The Pause button. Unpausing clears queued steps (core's rule).
pub fn press_pause(ctl: &mut SimControl) {
    ctl.paused = !ctl.paused;
    if !ctl.paused {
        ctl.steps = 0;
    }
}

/// The Layer slider as (upper-layer alpha factor, lower-layer cover alpha). -1 → (min_alpha, 0); 0 → (1, 0); 1 → (1, 1).
pub fn layer_alphas(v: f32, min_alpha: f32) -> (f32, f32) {
    let v = v.clamp(-1.0, 1.0);
    if v < 0.0 { (1.0 + v * (1.0 - min_alpha), 0.0) } else { (1.0, v) }
}
