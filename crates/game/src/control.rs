//! The speed, pause and step handlers. The UI buttons and the headless tests call the same functions.
//! Speed is written to core's SimSpeed (for Bevy's clock) and to sim's SimSettings.speed (which sim's apply_speed
//! copies to the virtual clock every frame).

use ln_core::{SimControl, SimSpeed, SimStats};
use sim::lifecycle::SimSettings;

/// A speed button: sets SimSpeed and SimSettings.speed to the same factor.
pub fn press_speed(speed: SimSpeed, sim_speed: &mut SimSpeed, settings: &mut SimSettings) {
    *sim_speed = speed;
    settings.speed = speed.factor();
}

/// The Pause button. Unpausing clears queued steps (core's rule).
pub fn press_pause(ctl: &mut SimControl) {
    ctl.paused = !ctl.paused;
    if !ctl.paused {
        ctl.steps = 0;
    }
}

/// The Step button: pauses and queues one tick.
pub fn press_step(ctl: &mut SimControl) {
    ctl.step();
}

/// The speed readout: the achieved speed, and " cap" when the frame was cut to 8 ticks.
pub fn speed_readout(stats: &SimStats) -> String {
    if stats.cap_hit {
        format!("{:.2}x cap", stats.achieved_speed)
    } else {
        format!("{:.2}x", stats.achieved_speed)
    }
}

/// The lower-dim slider's step, clamped to 0.3..=1.0.
pub fn step_dim(v: f32, dir: i32) -> f32 {
    (v + 0.1 * dir as f32).clamp(0.3, 1.0)
}

/// The weed-alpha slider's step, clamped to 0..=1.
/// One press of the Layer buttons, clamped to [-1, 1].
pub fn step_layer(v: f32, step: f32, dir: i32) -> f32 {
    let n = (v + step * dir as f32).clamp(-1.0, 1.0);
    if n.abs() < 1e-4 { 0.0 } else { n }
}

/// The Layer slider as (upper-layer alpha factor, lower-layer cover alpha). -1 → (min_alpha, 0); 0 → (1, 0); 1 → (1, 1).
pub fn layer_alphas(v: f32, min_alpha: f32) -> (f32, f32) {
    let v = v.clamp(-1.0, 1.0);
    if v < 0.0 { (1.0 + v * (1.0 - min_alpha), 0.0) } else { (1.0, v) }
}

pub fn step_weed(v: f32, dir: i32) -> f32 {
    (v + 0.05 * dir as f32).clamp(0.0, 1.0)
}
