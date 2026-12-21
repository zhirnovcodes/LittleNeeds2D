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

/// Ticks between two runs of work that can skip ticks at high speed: the speed divided by `div`, at least 1 (with div 1:
/// every 4th tick at x4, every tick at x1 and below). Its cost per second then stays near that at x1 or x`div`.
pub fn speed_every(speed: f64, div: f64) -> u64 {
    (speed / div).floor().max(1.0) as u64
}

/// The speed the clock runs at: Time<Virtual>'s relative speed (the game's buttons and the sim's run.speed both set it).
pub fn clock_speed(virt: Option<&Time<Virtual>>) -> f64 {
    virt.map_or(1.0, |v| v.relative_speed_f64())
}

/// Is the running tick the frame's last: what is left of the frame's time is less than one tick. Outside a fixed
/// loop (no Time<Fixed>) every tick counts as the last.
pub fn last_tick_of_frame(fixed: Option<&Time<Fixed>>) -> bool {
    fixed.is_none_or(|f| f.overstep() < f.timestep())
}

/// When work that skips ticks at high speed runs. It runs when `every` ticks have passed since its last run, and also
/// on a frame's last tick once half of them have passed. So a frame of 2 ticks at x4 does one pass, not one pass on
/// every other frame, and frames cost about the same. Every system on the same cadence keeps its own copy: they all
/// see the same ticks, so they agree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpeedCadence {
    last_run: Option<u64>,
}

impl SpeedCadence {
    /// Called once per tick: should the work run on `tick`. With every = 1 it runs on every tick.
    pub fn due(&mut self, tick: u64, every: u64, last_of_frame: bool) -> bool {
        let since = self.last_run.map_or(u64::MAX, |r| tick.saturating_sub(r));
        let run = every <= 1 || since >= every || (last_of_frame && since >= every.div_ceil(2));
        if run {
            self.last_run = Some(tick);
        }
        run
    }
}

/// Run condition: SpeedCadence with every = speed_every(clock speed, div). The work sees the world as it was up to
/// speed_every - 1 ticks ago, so behaviour at high speed differs a little from x1.
pub fn every_speed_ticks(
    div: f64,
) -> impl FnMut(Res<SimTick>, Option<Res<Time<Virtual>>>, Option<Res<Time<Fixed>>>) -> bool + Clone {
    let mut c = SpeedCadence::default();
    move |t: Res<SimTick>, v: Option<Res<Time<Virtual>>>, f: Option<Res<Time<Fixed>>>| {
        c.due(t.0, speed_every(clock_speed(v.as_deref()), div), last_tick_of_frame(f.as_deref()))
    }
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
