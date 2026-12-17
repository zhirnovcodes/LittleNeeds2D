//! The perf line (spec 8): one JSON line every perf_every_s real seconds, and on WASM the load time on the first
//! frame. JSON only, in the browser console (stdout only in headless tests).

use std::collections::VecDeque;

use bevy::prelude::*;
use bevy_time::Real;
use ln_core::{SimSpeed, SimStats, SimTick};
use stats::Stats;

use crate::render_cfg::RenderSettings;

/// Frame times for the p99, the fps average, and the period's tick count.
#[derive(Resource)]
pub struct PerfState {
    pub frame_ms: VecDeque<f32>,
    pub since: f32,
    pub wall: f64,
    pub ticks_at_last: u64,
    pub fps_ema: f32,
    pub frames: u64,
    pub first_frame_done: bool,
}

impl Default for PerfState {
    fn default() -> Self {
        Self { frame_ms: VecDeque::new(), since: 0.0, wall: 0.0, ticks_at_last: 0, fps_ema: 60.0, frames: 0, first_frame_done: false }
    }
}

impl PerfState {
    /// Smoothed frames per second, for the readouts.
    pub fn fps(&self) -> f32 {
        self.fps_ema
    }
}

/// The 99th percentile of a list of values (the largest one for fewer than 100 values).
pub fn p99(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let i = ((v.len() as f32) * 0.99).ceil() as usize;
    v[i.clamp(1, v.len()) - 1]
}

/// One decimal place, as a JSON number.
fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The one-line JSON for a period.
#[allow(clippy::too_many_arguments)]
pub fn perf_json(
    t_wall: f64,
    fps: f32,
    frame_ms_p99: f32,
    entities: usize,
    creatures: usize,
    speed: f64,
    achieved: f32,
    cap_hit: bool,
    ticks: u64,
) -> String {
    serde_json::json!({
        "t_wall": r1(t_wall),
        "fps": r1(fps as f64),
        "frame_ms_p99": r1(frame_ms_p99 as f64),
        "entities": entities,
        "creatures": creatures,
        "speed": speed,
        "achieved": achieved,
        "cap_hit": cap_hit,
        "ticks": ticks,
    })
    .to_string()
}

pub fn emit(line: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    println!("{line}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::log_1(&wasm_bindgen::JsValue::from_str(line));
}

/// Last: after measure_speed. Every perf_every_s real seconds one line; the first frame on WASM also logs the load time.
#[allow(clippy::too_many_arguments)]
pub fn perf_line(
    real: Res<Time<Real>>,
    settings: Res<RenderSettings>,
    sim_speed: Res<SimSpeed>,
    stats: Res<SimStats>,
    tick: Res<SimTick>,
    entities: Query<Entity>,
    creatures: Query<(), With<Stats>>,
    mut st: ResMut<PerfState>,
) {
    let dt = real.delta_secs();
    if !st.first_frame_done {
        st.first_frame_done = true;
        #[cfg(target_arch = "wasm32")]
        if let Some(w) = web_sys::window() {
            if let Some(p) = w.performance() {
                emit(&format!("{{\"load_ms\":{:.0}}}", p.now()));
            }
        }
    }
    st.frames += 1;
    st.wall += dt as f64;
    st.since += dt;
    if dt > 0.0 {
        let inst = 1.0 / dt;
        st.fps_ema = if st.frames == 1 { inst } else { st.fps_ema * 0.9 + inst * 0.1 };
    }
    st.frame_ms.push_back(dt * 1000.0);
    while st.frame_ms.len() > 600 {
        st.frame_ms.pop_front();
    }
    if st.since < settings.ui.perf_every_s {
        return;
    }
    let frames: Vec<f32> = st.frame_ms.iter().copied().collect();
    let fps = if st.since > 0.0 { frames.len() as f32 / frames.iter().sum::<f32>() * 1000.0 } else { 0.0 };
    let line = perf_json(
        st.wall,
        fps,
        p99(&frames),
        entities.iter().count(),
        creatures.iter().count(),
        sim_speed.factor(),
        stats.achieved_speed,
        stats.cap_hit,
        tick.0 - st.ticks_at_last,
    );
    emit(&line);
    st.ticks_at_last = tick.0;
    st.since = 0.0;
}
