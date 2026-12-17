//! The top bar: Load…, Restart (+ new seed), the input name, speed buttons, Pause, Step, the dim and weed sliders
//! (as +/- buttons), the overlay picker, zoom, and the readouts (4 Hz). Buttons use Interaction.

#![allow(deprecated)] // bevy_ui 0.20 names the button state Interaction (deprecated alias of the picking state); it is used here on purpose.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy_time::Real;
use dna::{Species, SpeciesRegistry};
use ln_core::{SimControl, SimSpeed, SimStats, SimTick};
use sim::lifecycle::SimSettings;
use stats::Stats;

use crate::app::{GameSettings, NewSeed};
use crate::control::{press_pause, press_speed, press_step, speed_readout, step_dim, step_layer, step_weed};
use crate::input::{input_text, load_text, CurrentInput, InputSource};
use crate::perf::PerfState;
use crate::render_cfg::{parse_render, RenderSettings};
use crate::ui::log::GameLog;
use crate::view::{zoom_step, View};

#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Load,
    Restart,
    NewSeed,
    Speed(SimSpeed),
    Pause,
    Step,
    DimDown,
    DimUp,
    WeedDown,
    WeedUp,
    LayerDown,
    LayerUp,
    Overlay,
    ZoomIn,
    ZoomOut,
}

/// The text a button shows, when it changes.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    Input,
    Seed,
    Pause,
    Dim,
    Weed,
    Layer,
    Overlay,
    Readout,
}

/// Ticks the 4 Hz text updates.
#[derive(Resource)]
pub struct UiClock(pub Timer);

impl Default for UiClock {
    fn default() -> Self {
        Self(Timer::new(Duration::from_millis(250), TimerMode::Repeating))
    }
}

/// A file picked by Load…, when it is ready.
pub struct Picked {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Slot {
    pub busy: bool,
    pub result: Option<Picked>,
}

/// The Load… dialog's result slot. The dialog runs as a local future in the browser.
#[derive(Resource, Default, Clone)]
pub struct PendingLoad(pub Arc<Mutex<Slot>>);

const BUTTON_BG: Color = Color::srgb(0.13, 0.24, 0.24);
const TEXT_FG: Color = Color::srgb(0.9, 0.95, 0.94);

fn button(cmd: &mut Commands, action: Action, text: &str, label: Option<Label>) -> Entity {
    let b = cmd
        .spawn((
            bevy::ui_widgets::Button,
            Interaction::default(),
            Node { padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)), ..default() },
            BackgroundColor(BUTTON_BG),
            action,
        ))
        .id();
    let mut t = cmd.spawn((Text::new(text), TextFont { font_size: bevy::text::FontSize::Px(14.0), ..default() }, TextColor(TEXT_FG)));
    if let Some(l) = label {
        t.insert(l);
    }
    let tid = t.id();
    cmd.entity(b).add_child(tid);
    b
}

fn label_text(cmd: &mut Commands, label: Label, text: &str) -> Entity {
    cmd.spawn((Text::new(text), TextFont { font_size: bevy::text::FontSize::Px(14.0), ..default() }, TextColor(TEXT_FG), label)).id()
}

pub fn spawn(mut cmd: Commands, source: Res<InputSource>) {
    let row = cmd
        .spawn(Node {
            position_type: PositionType::Absolute,
            top: Val::Px(0.0),
            left: Val::Px(0.0),
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            column_gap: Val::Px(6.0),
            row_gap: Val::Px(4.0),
            padding: UiRect::all(Val::Px(6.0)),
            align_items: AlignItems::Center,
            ..default()
        })
        .id();
    let mut kids = Vec::new();
    kids.push(button(&mut cmd, Action::Load, "Load…", None));
    kids.push(button(&mut cmd, Action::Restart, "Restart", None));
    kids.push(button(&mut cmd, Action::NewSeed, "new seed: off", Some(Label::Seed)));
    kids.push(label_text(&mut cmd, Label::Input, &source.label()));
    for (s, t) in [
        (SimSpeed::X0_5, "x0.5"),
        (SimSpeed::X1, "x1"),
        (SimSpeed::X2, "x2"),
        (SimSpeed::X3, "x3"),
        (SimSpeed::X4, "x4"),
    ] {
        kids.push(button(&mut cmd, Action::Speed(s), t, None));
    }
    kids.push(button(&mut cmd, Action::Pause, "Pause", Some(Label::Pause)));
    kids.push(button(&mut cmd, Action::Step, "Step", None));
    kids.push(button(&mut cmd, Action::DimDown, "-", None));
    kids.push(label_text(&mut cmd, Label::Dim, "dim"));
    kids.push(button(&mut cmd, Action::DimUp, "+", None));
    kids.push(button(&mut cmd, Action::WeedDown, "-", None));
    kids.push(label_text(&mut cmd, Label::Weed, "weed"));
    kids.push(button(&mut cmd, Action::WeedUp, "+", None));
    kids.push(button(&mut cmd, Action::LayerDown, "-", None));
    kids.push(label_text(&mut cmd, Label::Layer, "layer 0.00"));
    kids.push(button(&mut cmd, Action::LayerUp, "+", None));
    kids.push(button(&mut cmd, Action::Overlay, "Overlay", Some(Label::Overlay)));
    kids.push(button(&mut cmd, Action::ZoomOut, "zoom -", None));
    kids.push(button(&mut cmd, Action::ZoomIn, "zoom +", None));
    cmd.entity(row).add_children(&kids);

    let readout = cmd
        .spawn(Node {
            position_type: PositionType::Absolute,
            top: Val::Px(44.0),
            left: Val::Px(6.0),
            ..default()
        })
        .id();
    let text = label_text(&mut cmd, Label::Readout, "");
    cmd.entity(readout).add_child(text);
}

/// PreUpdate, before core's apply_controls: the buttons write SimSpeed, SimControl, SimSettings and the live settings.
#[allow(clippy::too_many_arguments)]
pub fn buttons(
    q: Query<(&Interaction, &Action), Changed<Interaction>>,
    mut sim_speed: ResMut<SimSpeed>,
    mut ctl: ResMut<SimControl>,
    mut sim_settings: ResMut<SimSettings>,
    mut game: ResMut<GameSettings>,
    mut view: ResMut<View>,
    mut seed: ResMut<NewSeed>,
    render: Res<RenderSettings>,
    pending: Res<PendingLoad>,
    current: Option<Res<CurrentInput>>,
    source: Res<InputSource>,
    mut log: ResMut<GameLog>,
    mut exit: MessageWriter<AppExit>,
) {
    for (i, action) in q.iter() {
        if *i != Interaction::Pressed {
            continue;
        }
        match *action {
            Action::Speed(s) => press_speed(s, &mut sim_speed, &mut sim_settings),
            Action::Pause => press_pause(&mut ctl),
            Action::Step => press_step(&mut ctl),
            Action::DimDown => game.lower_dim = step_dim(game.lower_dim, -1),
            Action::DimUp => game.lower_dim = step_dim(game.lower_dim, 1),
            Action::WeedDown => game.weed_alpha = step_weed(game.weed_alpha, -1),
            Action::WeedUp => game.weed_alpha = step_weed(game.weed_alpha, 1),
            Action::LayerDown => game.layer_view = step_layer(game.layer_view, render.colours.layer_step, -1),
            Action::LayerUp => game.layer_view = step_layer(game.layer_view, render.colours.layer_step, 1),
            Action::Overlay => game.overlay = game.overlay.next(),
            Action::NewSeed => seed.0 = !seed.0,
            Action::ZoomIn | Action::ZoomOut => {
                let dir = if *action == Action::ZoomIn { 1 } else { -1 };
                view.texel_px = zoom_step(&render.view.zoom_steps, view.texel_px, dir);
            }
            Action::Load => open_picker(pending.0.clone()),
            Action::Restart => {
                let Some(cur) = current.as_ref() else { continue };
                if let Err(e) = reload(&cur.input, &render, seed.0, &source.label()) {
                    log.push(render.ui.log_lines, format!("restart failed: {e}"));
                } else {
                    exit.write(AppExit::Success);
                }
            }
        }
    }
}

/// Native (only `cargo test` compiles it natively): no file dialog.
#[cfg(not(target_arch = "wasm32"))]
fn open_picker(_slot: Arc<Mutex<Slot>>) {}

/// Starts the Load… dialog (filter: .json and .ron).
#[cfg(target_arch = "wasm32")]
fn open_picker(slot: Arc<Mutex<Slot>>) {
    {
        let mut s = slot.lock().unwrap();
        if s.busy {
            return;
        }
        s.busy = true;
    }
    let work = async move {
        let picked = match rfd::AsyncFileDialog::new().add_filter("pond input or render", &["json", "ron"]).pick_file().await {
            Some(f) => {
                let name = f.file_name();
                let bytes = f.read().await;
                Some(Picked { name, bytes })
            }
            None => None,
        };
        let mut s = slot.lock().unwrap();
        s.busy = false;
        s.result = picked;
    };
    wasm_bindgen_futures::spawn_local(work);
}

/// Restart (and a Load of an input file): writes the input and the current render settings, then starts a new app.
fn reload(input: &sim::input::Input, render: &RenderSettings, new_seed: bool, name: &str) -> Result<(), String> {
    let mut input = input.clone();
    if new_seed {
        input.scenario.god_seed = None;
    }
    let text = input_text(&input)?;
    let render_text = ron::ser::to_string_pretty(render, ron::ser::PrettyConfig::default()).map_err(|e| e.to_string())?;
    #[cfg(target_arch = "wasm32")]
    return crate::input::reload_browser(&text, &render_text, name);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (text, render_text, name);
        Err("reload works only in the browser".into())
    }
}

/// PreUpdate-ish (Update): a picked file. A .ron file is render settings (applied live); a .json file is an input and
/// starts a new app. A bad file is logged and nothing changes.
#[allow(clippy::too_many_arguments)]
pub fn poll_load(
    pending: Res<PendingLoad>,
    mut render: ResMut<RenderSettings>,
    mut game: ResMut<GameSettings>,
    mut view: ResMut<View>,
    mut log: ResMut<GameLog>,
    mut exit: MessageWriter<AppExit>,
) {
    let picked = pending.0.lock().unwrap().result.take();
    let Some(p) = picked else { return };
    let text = match String::from_utf8(p.bytes) {
        Ok(t) => t,
        Err(_) => {
            log.push(render.ui.log_lines, format!("{}: not UTF-8 text", p.name));
            return;
        }
    };
    if p.name.to_ascii_lowercase().ends_with(".ron") {
        match parse_render(&text) {
            Ok(r) => {
                view.texel_px = r.view.texel_px;
                *game = GameSettings { overlay: game.overlay, ..GameSettings::from_render(&r) };
                log.push(r.ui.log_lines, format!("render settings: {}", p.name));
                crate::input::session_set("ln.render", &text);
                *render = r;
            }
            Err(e) => log.push(render.ui.log_lines, format!("{}: {e}", p.name)),
        }
        return;
    }
    match load_text(&text) {
        Ok(input) => {
            if let Err(e) = reload(&input, &render, false, &p.name) {
                log.push(render.ui.log_lines, format!("{}: {e}", p.name));
            } else {
                exit.write(AppExit::Success);
            }
        }
        Err(e) => log.push(render.ui.log_lines, format!("{}: {e}", p.name)),
    }
}

/// The 4 Hz readouts and labels.
#[allow(clippy::too_many_arguments)]
pub fn readouts(
    real: Res<Time<Real>>,
    mut clock: ResMut<UiClock>,
    tick: Res<SimTick>,
    sim_stats: Res<SimStats>,
    ctl: Res<SimControl>,
    game: Res<GameSettings>,
    seed: Res<NewSeed>,
    source: Res<InputSource>,
    perf: Res<PerfState>,
    registry: Res<SpeciesRegistry>,
    species: Query<&Species, With<Stats>>,
    entities: Query<Entity>,
    mut labels: Query<(&Label, &mut Text)>,
) {
    clock.0.tick(real.delta());
    if !clock.0.just_finished() {
        return;
    }
    let mut counts: std::collections::BTreeMap<u16, usize> = std::collections::BTreeMap::new();
    let mut creatures = 0usize;
    for s in &species {
        *counts.entry(s.0 .0).or_default() += 1;
        creatures += 1;
    }
    let pops: Vec<String> = counts
        .iter()
        .map(|(id, n)| {
            let name = registry.get(dna::SpeciesId(*id)).map(|i| i.name.clone()).unwrap_or_else(|| format!("#{id}"));
            format!("{name} {n}")
        })
        .collect();
    let line = format!(
        "t {:.1} s   tick {}   {:.0} fps   speed {}   entities {}   creatures {}   {}",
        tick.seconds(),
        tick.0,
        perf.fps(),
        speed_readout(&sim_stats),
        entities.iter().count(),
        creatures,
        pops.join(", ")
    );
    for (l, mut t) in &mut labels {
        let s: String = match l {
            Label::Readout => line.clone(),
            Label::Input => source.label(),
            Label::Seed => format!("new seed: {}", if seed.0 { "on" } else { "off" }),
            Label::Pause => if ctl.paused { "Resume".into() } else { "Pause".into() },
            Label::Dim => format!("dim {:.1}", game.lower_dim),
            Label::Weed => format!("weed {:.2}", game.weed_alpha),
            Label::Layer => format!("layer {:+.2}", game.layer_view),
            Label::Overlay => game.overlay.label(),
        };
        if t.0 != s {
            t.0 = s;
        }
    }
}
