//! The FPS watchdog (spec 12.4). The headless FPS is measured in whole windows of one wall second. After `grace_s`
//! of wall time, a stretch of windows below `min_fps` that lasts `for_s` stops the run. Pure: the caller feeds the
//! wall time and the frame count, nothing here reads a clock.

use serde::{Deserialize, Serialize};

/// The run group's `watchdog` key. `None` in the input turns the watchdog off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WatchdogCfg {
    /// Frames per wall second below which the run is slow.
    pub min_fps: f64,
    /// Wall seconds in a row below min_fps before the run stops.
    pub for_s: f64,
    /// Wall seconds at the start of a run that are not judged (the start-up bake).
    pub grace_s: f64,
}

impl Default for WatchdogCfg {
    fn default() -> Self {
        Self { min_fps: 30.0, for_s: 10.0, grace_s: 5.0 }
    }
}

/// Why a run was stopped: the reason text, the wall time of the stop and the FPS windows of the slow stretch.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub reason: String,
    pub at_wall_s: f64,
    pub fps_window: Vec<f64>,
}

/// Longest slow stretch kept in a Stop (older windows are dropped).
const WINDOW_CAP: usize = 120;

#[derive(Clone, Debug)]
pub struct Watchdog {
    pub min_fps: f64,
    pub for_s: f64,
    pub grace_s: f64,
    /// Start of the current window: (wall s, frames), None before the first feed.
    mark: Option<(f64, u64)>,
    /// Wall time where the current slow stretch began (never before the grace ends).
    low_since: Option<f64>,
    window: Vec<f64>,
}

impl Watchdog {
    pub fn new(cfg: &WatchdogCfg) -> Self {
        Self {
            min_fps: cfg.min_fps,
            for_s: cfg.for_s,
            grace_s: cfg.grace_s,
            mark: None,
            low_since: None,
            window: Vec::new(),
        }
    }

    /// None for `watchdog: None`: such a run is never stopped.
    pub fn for_cfg(cfg: &Option<WatchdogCfg>) -> Option<Self> {
        cfg.as_ref().map(Self::new)
    }

    /// Feeds the cumulative wall seconds and the cumulative frame count. Returns the stop once a slow stretch has
    /// lasted for_s seconds after the grace.
    pub fn feed(&mut self, wall_s: f64, frames: u64) -> Option<Stop> {
        let Some((t0, f0)) = self.mark else {
            self.mark = Some((wall_s, frames));
            return None;
        };
        let span = wall_s - t0;
        if span < 1.0 - 1e-9 {
            return None;
        }
        let fps = frames.saturating_sub(f0) as f64 / span;
        self.mark = Some((wall_s, frames));
        self.judge(t0, wall_s, fps)
    }

    fn judge(&mut self, start: f64, end: f64, fps: f64) -> Option<Stop> {
        if end <= self.grace_s || fps >= self.min_fps {
            self.low_since = None;
            self.window.clear();
            return None;
        }
        let since = *self.low_since.get_or_insert(start.max(self.grace_s));
        self.window.push((fps * 100.0).round() / 100.0);
        if self.window.len() > WINDOW_CAP {
            self.window.remove(0);
        }
        if end - since >= self.for_s - 1e-9 {
            return Some(Stop {
                reason: format!(
                    "FPS below {} for {} s (after a {} s grace)",
                    self.min_fps, self.for_s, self.grace_s
                ),
                at_wall_s: end,
                fps_window: self.window.clone(),
            });
        }
        None
    }
}
