use std::time::Duration;

use bevy_ecs::change_detection::DetectChanges;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::SystemSet;
use bevy_ecs::system::{Local, Res, ResMut};
use bevy_time::{Fixed, Real, Time, Virtual};
use serde::{Deserialize, Serialize};

pub const TICK_HZ: f64 = 30.0;
pub const DT: f32 = 1.0 / 30.0;
pub const MAX_TICKS_PER_FRAME: u32 = 8;

/// Speed presets. Applied to Bevy's Time<Virtual> when changed.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SimSpeed {
    X0_5,
    #[default]
    X1,
    X2,
    X3,
    X4,
}

impl SimSpeed {
    pub const ALL: [SimSpeed; 5] = [SimSpeed::X0_5, SimSpeed::X1, SimSpeed::X2, SimSpeed::X3, SimSpeed::X4];

    pub fn factor(self) -> f64 {
        match self {
            Self::X0_5 => 0.5,
            Self::X1 => 1.0,
            Self::X2 => 2.0,
            Self::X3 => 3.0,
            Self::X4 => 4.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X0_5 => "x0.5",
            Self::X1 => "x1",
            Self::X2 => "x2",
            Self::X3 => "x3",
            Self::X4 => "x4",
        }
    }
}

/// Written by hosts and UI. Step pauses first, then queues one tick (D11).
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct SimControl {
    pub paused: bool,
    pub steps: u32,
}

impl SimControl {
    pub fn step(&mut self) {
        self.paused = true;
        self.steps = self.steps.saturating_add(1);
    }
}

/// Ticks completed. Incremented in FixedFirst, so during tick k systems read k.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimTick(pub u64);

impl SimTick {
    pub fn seconds(&self) -> f64 {
        self.0 as f64 / TICK_HZ
    }
}

/// Display data for hosts and UI only. No simulation system reads it.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct SimStats {
    pub ticks_last_frame: u32,
    pub achieved_speed: f32,
    pub cap_hit: bool,
}

/// Ticks counted since the last measure_speed. Written by count_tick, read and cleared by measure_speed.
#[derive(Resource, Default, Debug)]
pub struct FrameTicks(pub u32);

/// Chained inside FixedUpdate.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TickSet {
    Physics,
    Behaviour,
    Post,
}

/// PreUpdate: push SimSpeed and SimControl into Bevy's clocks.
pub fn apply_controls(
    speed: Res<SimSpeed>,
    mut ctl: ResMut<SimControl>,
    mut virt: ResMut<Time<Virtual>>,
    mut fixed: ResMut<Time<Fixed>>,
) {
    if speed.is_changed() {
        virt.set_relative_speed_f64(speed.factor());
    }
    if ctl.paused != virt.is_paused() {
        if ctl.paused {
            virt.pause();
        } else {
            virt.unpause();
        }
    }
    if !ctl.paused {
        ctl.steps = 0; // unpausing clears queued steps (D11)
    }
    if ctl.paused && ctl.steps > 0 {
        let step = fixed.timestep();
        fixed.accumulate_overstep(step); // the fixed loop runs exactly once this frame
        ctl.steps -= 1;
    }
}

/// FixedFirst: count the tick.
pub fn count_tick(mut t: ResMut<SimTick>, mut frame_ticks: ResMut<FrameTicks>) {
    t.0 += 1;
    frame_ticks.0 += 1;
}

/// Last: ticks this frame, cap hit, achieved speed over the last real second.
pub fn measure_speed(
    real: Res<Time<Real>>,
    virt: Res<Time<Virtual>>,
    mut frame_ticks: ResMut<FrameTicks>,
    mut stats: ResMut<SimStats>,
    mut window: Local<(f64, u64)>,
) {
    stats.ticks_last_frame = std::mem::take(&mut frame_ticks.0);
    // Bevy clamps the virtual delta (real * speed) to max_delta; a cap hit is that clamp.
    let scaled = real.delta().mul_f64(virt.relative_speed_f64());
    stats.cap_hit = !virt.is_paused() && scaled > virt.max_delta();
    window.0 += real.delta_secs_f64();
    window.1 += stats.ticks_last_frame as u64;
    if window.0 >= 1.0 {
        stats.achieved_speed = (window.1 as f64 / TICK_HZ / window.0) as f32;
        *window = (0.0, 0);
    }
}

/// Run condition: true on ticks where tick % n == offset % n. A system gated this way uses n × DT as its dt.
pub fn every_ticks(n: u64, offset: u64) -> impl FnMut(Res<SimTick>) -> bool + Clone {
    assert!(n > 0);
    move |t: Res<SimTick>| t.0 % n == offset % n
}

/// Time-slicing: an entity does its work on 1 tick in k.
pub const fn in_slice(entity_index: u32, k: u32, tick: u64) -> bool {
    (entity_index % k) as u64 == tick % k as u64
}

/// 0.5 s -> 15 ticks. Never 0.
pub fn secs_to_ticks(s: f32) -> u32 {
    ((s * 30.0).round() as u32).max(1)
}

/// The virtual-time cap: 8 ticks' worth of sim time. Bevy clamps the virtual delta, so this is speed-independent.
pub fn max_delta() -> Duration {
    Duration::from_secs_f64(MAX_TICKS_PER_FRAME as f64 / TICK_HZ)
}
