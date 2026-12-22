//! The map load: how long the colour map and the physics take per tick, measured in whole wall seconds. This is what
//! the bacteria and the headless watchdog judge "too slow" by, instead of the FPS: the FPS changes with the time speed
//! (x1..x4) and with rendering, the map time per tick does not.
//!
//! The signal of a window is `ms per tick` = (colour ms + physics ms summed over the window's ticks) / (ticks in the
//! window). A tick that skips a pass (at x2 and above) counts with what it spent, 0 for the skipped pass. At x1 a tick
//! has 33 ms of wall time, so maps alone above ~30 ms per tick cannot keep real time. Pure: the host feeds the ms and
//! the wall time, nothing here reads a clock.

use bevy_ecs::prelude::{Res, ResMut};
use bevy_ecs::resource::Resource;
use maps::MapsMetrics;
use physics::PhysicsMetrics;

/// One window's map time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapReading {
    /// Average ms per tick of colour map + physics in the window.
    pub ms: f64,
    pub start_s: f64,
    pub end_s: f64,
}

/// A longer gap than this between two frames is a stopped page (a hidden browser tab), not a slow sim.
const GAP_S: f64 = 2.0;

#[derive(Resource, Default, Clone, Debug)]
pub struct MapMeter {
    /// Cumulative ms of the colour map and the physics, and the ticks they were measured over.
    pub total_ms: f64,
    pub total_ticks: u64,
    /// Start of the current window: (wall s, total ms, total ticks).
    mark: Option<(f64, f64, u64)>,
    last_s: f64,
    /// The newest window, handed out once (the consumer takes it).
    pub reading: Option<MapReading>,
    /// A gap was seen since the consumer last took it.
    pub gap: bool,
    /// Cumulative ms of the colour map and of the physics alone (their sum is total_ms), for the report.
    pub color_ms: f64,
    pub physics_ms: f64,
    /// Every closed window with ticks, for the report: [end wall s, ms per tick]. Kept whatever the grace.
    pub history: Vec<[f64; 2]>,
}

impl MapMeter {
    /// Adds one tick's map ms.
    pub fn add_tick(&mut self, ms: f64) {
        self.total_ms += ms.max(0.0);
        self.total_ticks += 1;
    }

    /// Adds one tick's colour and physics ms (their sum goes to total_ms).
    pub fn add_parts(&mut self, color: f64, physics: f64) {
        self.color_ms += color.max(0.0);
        self.physics_ms += physics.max(0.0);
        self.add_tick(color + physics);
    }

    /// Feeds the wall seconds since the first frame, once per frame. A window closes after one wall second; its reading
    /// is None for the first `grace_s` wall seconds, over a gap, or when no tick ran in it.
    pub fn feed(&mut self, wall_s: f64, grace_s: f64) {
        let gap = wall_s - self.last_s > GAP_S;
        self.last_s = wall_s;
        let now = (wall_s, self.total_ms, self.total_ticks);
        let Some((t0, m0, k0)) = self.mark.filter(|_| !gap) else {
            self.mark = Some(now);
            self.reading = None;
            self.gap |= gap;
            return;
        };
        if wall_s - t0 < 1.0 {
            return;
        }
        self.mark = Some(now);
        let ticks = self.total_ticks - k0;
        if ticks > 0 {
            self.history.push([wall_s, (self.total_ms - m0) / ticks as f64]);
        }
        self.reading = (t0 >= grace_s && ticks > 0).then(|| MapReading {
            ms: (self.total_ms - m0) / ticks as f64,
            start_s: t0,
            end_s: wall_s,
        });
    }
}

/// FixedLast: adds the tick's colour and physics ms, and zeroes the colour ms so the next tick starts clean.
pub fn map_tick_system(mut meter: ResMut<MapMeter>, mut maps: ResMut<MapsMetrics>, physics: Res<PhysicsMetrics>) {
    let phys = physics.density_ms + physics.push_ms + physics.motion_ms;
    meter.add_parts(maps.color_ms, phys);
    maps.color_ms = 0.0;
}
