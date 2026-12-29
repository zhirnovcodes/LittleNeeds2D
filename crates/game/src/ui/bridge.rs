//! The link to the page. Each frame the game takes the page's commands (a JSON array) and sends the camera; a few times
//! a second, and at once after a command, it sends the state as JSON. Natively (only `cargo test`) the page calls do nothing.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_time::Real;
use dna::{Age, Pregnant, Species, SpeciesRegistry};
use ln_core::{footprint_side, Render, SimControl, SimSpeed, SimTick, Transform2, Vec2};
use maps::WorldSize;
use needs::{Advertisers, NeedCurves};
use serde::Deserialize;
use sim::lifecycle::SimSettings;
use sim::metrics::Recorder;
use stats::{Sex, StatKind, Stats};

use crate::app::GameSettings;
use crate::control::{press_pause, press_speed, speed_by};
use crate::input::{restart, CurrentInput};
use crate::perf::{emit, PerfState, SystemTimes};
use crate::render_cfg::RenderSettings;
use crate::sprites::creature_type;
use crate::ui::panel::{self, CreatureState, UiState};
use crate::ui::select::{pick, Selected};
use crate::view::{world_to_screen, View, ViewTarget};

/// A command from the page. Pixels are CSS px; x and y are offsets from the window centre, y down.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "c", rename_all = "snake_case")]
pub enum Command {
    Play,
    /// One speed up (1) or down (-1).
    Speed { d: i32 },
    Layer { v: f32 },
    /// To zoom z, keeping the point (x, y) still.
    Zoom { z: f32, x: f32, y: f32 },
    /// Drag by this many px.
    Pan { x: f32, y: f32 },
    /// To a place in the world, 0 to 1 from its top left corner.
    Go { x: f32, y: f32 },
    /// Click; r is the least hit radius in px (larger for fingers).
    Click { x: f32, y: f32, r: f32 },
    Find,
    Fit,
    /// A new world from the page's random seed.
    NewRun { seed: u32 },
    Restart,
    /// Menu > Open file: the text of the chosen settings JSON.
    OpenFile { text: String },
}

/// Parses the page's array. A bad array is logged and dropped.
pub fn parse_commands(text: &str) -> Vec<Command> {
    if text.is_empty() {
        return Vec::new();
    }
    serde_json::from_str(text).unwrap_or_else(|e| {
        emit(&format!("{{\"bad_command\":\"{e}\"}}"));
        Vec::new()
    })
}

/// Functions ui/ui.js defines on window.
#[cfg(target_arch = "wasm32")]
pub mod page {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = lnTake)]
        pub fn take() -> String;
        #[wasm_bindgen(js_name = lnState)]
        pub fn state(json: &str);
        /// The camera now: centre and size as shares of the world, and the zoom it is going to.
        #[wasm_bindgen(js_name = lnView)]
        pub fn view(x: f32, y: f32, w: f32, h: f32, zoom: f32);
        #[wasm_bindgen(js_name = lnMap)]
        pub fn map(w: u32, h: u32, rgba: &[u8]);
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub mod page {
    pub fn take() -> String {
        String::new()
    }
    pub fn state(_json: &str) {}
    pub fn view(_x: f32, _y: f32, _w: f32, _h: f32, _zoom: f32) {}
    pub fn map(_w: u32, _h: u32, _rgba: &[u8]) {}
}

/// A message for the page, sent with the next state and then cleared.
#[derive(Resource, Default)]
pub struct Notice(pub Option<String>);

/// Set when the state must be sent this frame.
#[derive(Resource, Default)]
pub struct SendNow(pub bool);

/// PreUpdate, before core's apply_controls: runs the page's commands.
#[allow(clippy::too_many_arguments)]
pub fn commands(
    windows: Query<&Window, With<PrimaryWindow>>,
    ws: Res<WorldSize>,
    render: Res<RenderSettings>,
    current: Res<CurrentInput>,
    view: Res<View>,
    bodies: Query<(Entity, &Transform2), With<Stats>>,
    mut target: ResMut<ViewTarget>,
    mut sim_speed: ResMut<SimSpeed>,
    mut ctl: ResMut<SimControl>,
    mut sim_settings: ResMut<SimSettings>,
    mut game: ResMut<GameSettings>,
    mut selected: ResMut<Selected>,
    mut now: ResMut<SendNow>,
    mut notice: ResMut<Notice>,
) {
    let list = parse_commands(&page::take());
    if list.is_empty() {
        return;
    }
    now.0 = true;
    let range = (render.view.zoom_min, render.view.zoom_max);
    for c in list {
        match c {
            Command::Play => press_pause(&mut ctl),
            Command::Speed { d } => press_speed(speed_by(*sim_speed, d), &mut sim_speed, &mut sim_settings),
            Command::Layer { v } if v.is_finite() => game.layer_view = v.clamp(-1.0, 1.0),
            Command::Zoom { z, x, y } => target.zoom_to(z, Vec2::new(x, -y), range),
            Command::Pan { x, y } => {
                let px = target.0.texel_px;
                target.0.centre += Vec2::new(-x, y) / px;
            }
            Command::Go { x, y } => target.0.centre = Vec2::new(x * ws.w as f32, (1.0 - y) * ws.h as f32),
            Command::Click { x, y, r } => {
                let at = view.centre + Vec2::new(x, -y) / view.texel_px;
                selected.0 = pick(
                    at,
                    r / view.texel_px,
                    bodies.iter().map(|(e, t)| (e, world_to_screen(t.pos, *ws), footprint_side(t.size) as f32)),
                );
            }
            Command::Find => {
                if let Some((_, t)) = selected.0.and_then(|e| bodies.get(e).ok()) {
                    target.0.centre = world_to_screen(t.pos, *ws);
                    target.0.texel_px = target.0.texel_px.max(render.view.find_px).min(range.1);
                }
            }
            Command::Fit => {
                if let Ok(win) = windows.single() {
                    let fit = (win.width() / ws.w as f32).min(win.height() / ws.h as f32);
                    target.0.texel_px = fit.clamp(range.0, range.1);
                    target.0.centre = Vec2::new(ws.w as f32, ws.h as f32) / 2.0;
                }
            }
            Command::OpenFile { text } => {
                if let Err(e) = crate::input::open_text(&text) {
                    emit(&serde_json::json!({ "open_failed": e }).to_string());
                    notice.0 = Some(e);
                }
            }
            Command::NewRun { seed } => {
                if let Err(e) = restart(&current, Some(seed as u64)) {
                    emit(&serde_json::json!({ "restart_failed": e }).to_string());
                }
            }
            Command::Restart => {
                if let Err(e) = restart(&current, None) {
                    emit(&serde_json::json!({ "restart_failed": e }).to_string());
                }
            }
            Command::Layer { .. } => {}
        }
    }
}

/// Every frame: the camera, for the frame on the corner map and the zoom slider.
pub fn send_view(windows: Query<&Window, With<PrimaryWindow>>, ws: Res<WorldSize>, view: Res<View>, target: Res<ViewTarget>) {
    let Ok(win) = windows.single() else { return };
    let (w, h) = (ws.w as f32, ws.h as f32);
    let size = view.size_units(Vec2::new(win.width(), win.height()));
    page::view(view.centre.x / w, 1.0 - view.centre.y / h, size.x / w, size.y / h, target.0.texel_px);
}

type Creature<'a> = (
    &'a Species,
    &'a Sex,
    &'a Age,
    &'a Stats,
    &'a Render,
    &'a actions::ActionChain,
    Option<&'a Advertisers>,
    Option<&'a NeedCurves>,
    Has<Pregnant>,
);

/// ui.text_hz times a second, and after a command: the state.
#[allow(clippy::too_many_arguments)]
pub fn send_state(
    real: Res<Time<Real>>,
    mut wait: Local<f32>,
    mut now: ResMut<SendNow>,
    settings: Res<RenderSettings>,
    ws: Res<WorldSize>,
    perf: Res<PerfState>,
    times: Res<SystemTimes>,
    ctl: Res<SimControl>,
    sim_speed: Res<SimSpeed>,
    tick: Res<SimTick>,
    (rec, bacteria, mut notice, counts): (Res<Recorder>, Res<sim::bacteria::Bacteria>, ResMut<Notice>, Res<crate::perf::DrawCounts>),
    game: Res<GameSettings>,
    registry: Res<SpeciesRegistry>,
    all: Query<(), With<Stats>>,
    creatures: Query<Creature>,
    mut selected: ResMut<Selected>,
) {
    *wait -= real.delta_secs();
    if *wait > 0.0 && !now.0 {
        return;
    }
    *wait = 1.0 / settings.ui.text_hz;
    now.0 = false;
    let creature = selected.0.and_then(|e| {
        let (species, sex, age, s, render, chain, ads, curves, pregnant) = creatures.get(e).ok()?;
        let kind = creature_type(&registry, species.0);
        let name = registry.get(species.0).map(|i| i.name.clone()).unwrap_or_default();
        Some(CreatureState {
            id: e.to_string(),
            kind: kind.map(|k| k.to_string()),
            title: name,
            color: panel::hex(render.color()),
            male: panel::is_male(*sex),
            age: age.0 as u32,
            health: panel::health_step(s.get(StatKind::Health)),
            pregnant,
            stats: panel::BARS.map(|k| s.get(k).round().clamp(0.0, 100.0) as u32),
            chain: panel::chain_icons(chain),
            needs: ads.zip(curves).map(|(a, c)| panel::need_rows(a, s, c)).unwrap_or_default(),
        })
    });
    // The creature died or was never there.
    if selected.0.is_some() && creature.is_none() {
        selected.0 = None;
    }
    let state = UiState {
        fps: perf.fps().round() as u32,
        systems: times.rows(),
        sprites: counts.sprites,
        materials: counts.materials,
        new_materials: counts.new_materials,
        paused: ctl.paused,
        speed: sim_speed.factor(),
        time: tick.seconds() as u64,
        population: all.iter().count(),
        births: rec.births,
        deaths: rec.deaths_total,
        infection: bacteria.living(tick.0).map(|c| match c {
            sim::bacteria::Cause::Slow(_) => "slow",
            sim::bacteria::Cause::Population(_) => "crowd",
        }),
        layer: game.layer_view,
        world: panel::world(*ws),
        zoom: (settings.view.zoom_min, settings.view.zoom_max),
        creature,
        notice: notice.0.take(),
    };
    if let Ok(json) = serde_json::to_string(&state) {
        page::state(&json);
    }
}
