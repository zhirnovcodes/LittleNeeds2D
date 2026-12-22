//! The map-time watchdog (spec 12.4). The headless run is measured in whole windows of one wall second; a window's
//! signal is the average wall ms per tick that the colour map and the physics took (see `map_load`), not the FPS, so it
//! does not depend on the time speed. After `grace_s` of wall time, a stretch of windows above `max_ms` that lasts
//! `for_s` stops the run. Pure: the caller feeds the wall time, the cumulative map ms and the tick count, nothing here
//! reads a clock.

use serde::{Deserialize, Serialize};

/// The run group's `watchdog` key. `None` in the input turns the watchdog off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WatchdogCfg {
    /// Map ms per tick (colour map + physics) above which a wall second is slow. A tick has 33 ms at x1.
    pub max_ms: f64,
    /// Wall seconds in a row above max_ms before the run stops.
    pub for_s: f64,
    /// Wall seconds at the start of a run that are not judged (the start-up bake).
    pub grace_s: f64,
}

impl Default for WatchdogCfg {
    fn default() -> Self {
        Self { max_ms: 40.0, for_s: 10.0, grace_s: 5.0 }
    }
}

/// Why a run was stopped: the reason text, the wall time of the stop and the map ms per tick of each window of the
/// slow stretch.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub reason: String,
    pub at_wall_s: f64,
    pub ms_window: Vec<f64>,
}

/// Longest slow stretch kept in a Stop (older windows are dropped).
const WINDOW_CAP: usize = 120;

#[derive(Clone, Debug)]
pub struct Watchdog {
    pub max_ms: f64,
    pub for_s: f64,
    pub grace_s: f64,
    /// Start of the current window: (wall s, cumulative ms, ticks), None before the first feed.
    mark: Option<(f64, f64, u64)>,
    /// Wall time where the current slow stretch began (never before the grace ends).
    slow_since: Option<f64>,
    window: Vec<f64>,
}

impl Watchdog {
    pub fn new(cfg: &WatchdogCfg) -> Self {
        Self {
            max_ms: cfg.max_ms,
            for_s: cfg.for_s,
            grace_s: cfg.grace_s,
            mark: None,
            slow_since: None,
            window: Vec::new(),
        }
    }

    /// None for `watchdog: None`: such a run is never stopped.
    pub fn for_cfg(cfg: &Option<WatchdogCfg>) -> Option<Self> {
        cfg.as_ref().map(Self::new)
    }

    /// Feeds the cumulative wall seconds, the cumulative map ms and the cumulative tick count. Returns the stop once a
    /// slow stretch has lasted for_s seconds after the grace. A window with no tick is not slow.
    pub fn feed(&mut self, wall_s: f64, total_ms: f64, ticks: u64) -> Option<Stop> {
        let Some((t0, m0, k0)) = self.mark else {
            self.mark = Some((wall_s, total_ms, ticks));
            return None;
        };
        let span = wall_s - t0;
        if span < 1.0 - 1e-9 {
            return None;
        }
        self.mark = Some((wall_s, total_ms, ticks));
        let n = ticks.saturating_sub(k0);
        let ms = if n == 0 { 0.0 } else { (total_ms - m0) / n as f64 };
        self.judge(t0, wall_s, ms)
    }

    fn judge(&mut self, start: f64, end: f64, ms: f64) -> Option<Stop> {
        if end <= self.grace_s || ms <= self.max_ms {
            self.slow_since = None;
            self.window.clear();
            return None;
        }
        let since = *self.slow_since.get_or_insert(start.max(self.grace_s));
        self.window.push((ms * 100.0).round() / 100.0);
        if self.window.len() > WINDOW_CAP {
            self.window.remove(0);
        }
        if end - since >= self.for_s - 1e-9 {
            return Some(Stop {
                reason: format!(
                    "map time above {} ms per tick (colour map + physics) for {} s (after a {} s grace); last window {:.1} ms",
                    self.max_ms, self.for_s, self.grace_s, ms
                ),
                at_wall_s: end,
                ms_window: self.window.clone(),
            });
        }
        None
    }
}
