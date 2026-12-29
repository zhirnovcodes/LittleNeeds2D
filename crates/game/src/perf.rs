//! The perf line (spec 8): one JSON line every perf_every_s real seconds, and on WASM the load time on the first
//! frame. JSON only, in the browser console (stdout only in headless tests).

use std::collections::VecDeque;

use std::sync::Mutex;

use bevy::prelude::*;
use bevy::sprite_render::SpriteMeshMaterial;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_platform::time::Instant;
use bevy_time::Real;
use ln_core::{measure_speed, SimSpeed, SimStats, SimTick};
use maps::MapsSet;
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
    counts: DrawCounts,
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
        "sprites": counts.sprites,
        "materials": counts.materials,
        "new_materials": counts.new_materials,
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
    counts: Res<DrawCounts>,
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
        *counts,
    );
    emit(&line);
    st.ticks_at_last = tick.0;
    st.since = 0.0;
}

/// The rows of the FPS panel, in display order.
const ROWS: [&str; 10] =
    ["Rendering", "Color maps", "Vision", "Need based", "Actions", "Pathfinding", "Physics", "Stats", "DNA", "Frame"];

/// Smoothed ms per frame of each row. The sim rows add up the ticks of the frame. Frame is the whole frame, waiting for
/// the screen included.
#[derive(Resource, Default)]
pub struct SystemTimes {
    frame: [f64; ROWS.len()],
    ema: [f64; ROWS.len()],
    color_t0: Option<Instant>,
}

impl SystemTimes {
    pub fn rows(&self) -> Vec<(&'static str, f32)> {
        ROWS.iter().zip(self.ema).map(|(n, v)| (*n, (v * 100.0).round() as f32 / 100.0)).collect()
    }
}

/// The end of the main world's frame, and the ms from there to the end of the render world's frame (it has no access to
/// the main world's resources).
static RENDER: Mutex<(Option<Instant>, f64)> = Mutex::new((None, 0.0));

/// Draw cost counters, measured in the main world (Bevy 0.20 draws sprites as meshes with one SpriteMeshMaterial per
/// distinct sprite look, so the materials are what costs).
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct DrawCounts {
    /// Sprites seen by a camera (last frame's visibility).
    pub sprites: u32,
    /// Live sprite materials.
    pub materials: u32,
    /// Sprite materials created this frame.
    pub new_materials: u32,
}

/// Last, before the perf line: measures the draw counters.
fn count_draws(
    mut counts: ResMut<DrawCounts>,
    visible: Query<&ViewVisibility, With<Sprite>>,
    materials: Option<Res<Assets<SpriteMeshMaterial>>>,
    mut events: MessageReader<AssetEvent<SpriteMeshMaterial>>,
) {
    counts.sprites = visible.iter().filter(|v| v.get()).count() as u32;
    counts.materials = materials.map_or(0, |m| m.len() as u32);
    counts.new_materials = events.read().filter(|e| matches!(e, AssetEvent::Added { .. })).count() as u32;
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn color_start(mut t: ResMut<SystemTimes>) {
    t.color_t0 = Some(Instant::now());
}

fn color_end(mut t: ResMut<SystemTimes>) {
    if let Some(t0) = t.color_t0.take() {
        t.frame[1] += ms_since(t0);
    }
}

/// FixedLast: adds this tick's times of the crates that measure themselves.
#[allow(clippy::too_many_arguments)]
fn add_tick(
    mut t: ResMut<SystemTimes>,
    vision: Res<vision::VisionMetrics>,
    needs: Res<needs::NeedsMetrics>,
    ai: Res<need_based_ai::NeedAiMetrics>,
    actions: Res<actions::ActionsMetrics>,
    path: Res<pathfinding::PathMetrics>,
    physics: Res<physics::PhysicsMetrics>,
    stats: Res<stats::StatsMetrics>,
    dna: Res<dna::DnaMetrics>,
) {
    let tick = [
        vision.scan_ms + vision.long_ms,
        needs.ms + ai.ms,
        actions.ms_run + actions.ms_bite,
        path.nav_ms + path.solve_ms,
        physics.density_ms + physics.push_ms + physics.motion_ms,
        stats.ms,
        dna.ms,
    ];
    for (sum, ms) in t.frame[2..9].iter_mut().zip(tick) {
        *sum += ms;
    }
}

/// Last: folds the frame into the averages and starts the render clock.
fn end_frame(real: Res<Time<Real>>, mut t: ResMut<SystemTimes>) {
    let mut render = RENDER.lock().unwrap();
    t.frame[0] = render.1;
    t.frame[9] = real.delta_secs_f64() * 1000.0;
    for i in 0..ROWS.len() {
        t.ema[i] += (t.frame[i] - t.ema[i]) * 0.1;
    }
    t.frame = [0.0; ROWS.len()];
    render.0 = Some(Instant::now());
}

fn end_render() {
    let mut r = RENDER.lock().unwrap();
    if let Some(t0) = r.0.take() {
        r.1 = ms_since(t0);
    }
}

/// Measures the rows of the FPS panel.
pub struct TimesPlugin;

impl Plugin for TimesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SystemTimes>()
            .init_resource::<DrawCounts>()
            .add_message::<AssetEvent<SpriteMeshMaterial>>()
            .add_systems(Last, count_draws.before(measure_speed))
            .add_systems(
                FixedUpdate,
                (
                    color_start.in_set(ln_core::TickSet::Behaviour).before(MapsSet::Color),
                    color_end.after(MapsSet::Color).before(MapsSet::Comfort),
                ),
            )
            .add_systems(FixedLast, add_tick)
            .add_systems(Last, end_frame.after(measure_speed));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Render, end_render.after(RenderSystems::PostCleanup));
        }
    }
}
