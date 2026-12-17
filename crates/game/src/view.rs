//! World <-> screen, the camera state, zoom steps and clamping. Pure functions; no window needed.
//!
//! Bevy units: 1 unit = 1 texel, y up. A metre is 10 units. Maps' row 0 is the top, so y is flipped:
//! a position (x, y) in metres is at (10 x, h - 10 y) in Bevy units.

use bevy::prelude::Resource;
use ln_core::Vec2;
use maps::WorldSize;

/// Metres to Bevy units.
pub fn world_to_screen(pos_m: Vec2, ws: WorldSize) -> Vec2 {
    Vec2::new(pos_m.x * 10.0, ws.h as f32 - pos_m.y * 10.0)
}

/// Bevy units to metres. The inverse of world_to_screen.
pub fn screen_to_world(p: Vec2, ws: WorldSize) -> Vec2 {
    Vec2::new(p.x / 10.0, (ws.h as f32 - p.y) / 10.0)
}

/// Keeps the view centre so the view stays inside the world. A view larger than the world on an axis centres on it.
pub fn clamp_camera(centre: Vec2, view: Vec2, ws: WorldSize) -> Vec2 {
    let clamp_axis = |c: f32, v: f32, len: f32| -> f32 {
        if v >= len { len / 2.0 } else { c.clamp(v / 2.0, len - v / 2.0) }
    };
    Vec2::new(clamp_axis(centre.x, view.x, ws.w as f32), clamp_axis(centre.y, view.y, ws.h as f32))
}

/// The next zoom step in `steps` from `texel_px` (dir > 0 zooms in, dir < 0 out), clamped at the ends.
/// A value not in the list is first snapped to the nearest step.
pub fn zoom_step(steps: &[f32], texel_px: f32, dir: i32) -> f32 {
    assert!(!steps.is_empty(), "zoom_steps must not be empty");
    let cur = steps
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - texel_px).abs().total_cmp(&(b.1 - texel_px).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let next = (cur as i64 + dir.signum() as i64).clamp(0, steps.len() as i64 - 1) as usize;
    steps[next]
}

/// The centre after a zoom from `old_px` to `new_px` that keeps the world point under the cursor still.
/// `cursor_off_px` is the cursor's offset from the window centre, in screen pixels (y up).
pub fn zoom_about(centre: Vec2, cursor_off_px: Vec2, old_px: f32, new_px: f32) -> Vec2 {
    let under = centre + cursor_off_px / old_px;
    under - cursor_off_px / new_px
}

/// Camera state, in Bevy units. `texel_px` is the zoom: the camera's orthographic scale is 1 / texel_px.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub centre: Vec2,
    pub texel_px: f32,
}

impl View {
    /// The visible size in Bevy units for a window of `win_px` pixels.
    pub fn size_units(&self, win_px: Vec2) -> Vec2 {
        win_px / self.texel_px
    }
}

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_time::{Real, Time};

use crate::render_cfg::RenderSettings;

/// The left-button gesture: a press that moves more than drag_px pans; a press and release that does not is a click.
#[derive(Resource, Default, Debug)]
pub struct Drag {
    pub press: Option<Vec2>,
    pub last: Vec2,
    pub active: bool,
    /// Set on release of a click (not a drag); taken by click_select.
    pub click: Option<Vec2>,
}

/// Marks the one 2D camera.
#[derive(Component)]
pub struct MainCamera;

pub fn setup_camera(mut cmd: Commands, view: Res<View>) {
    cmd.spawn((
        Camera2d,
        MainCamera,
        Transform::from_xyz(view.centre.x, view.centre.y, 999.0),
        Projection::Orthographic(OrthographicProjection { scale: 1.0 / view.texel_px, ..OrthographicProjection::default_2d() }),
    ));
}

/// Pan, zoom, Home and the drag gesture. Writes View; camera_apply copies it to the camera.
#[allow(clippy::too_many_arguments)]
pub fn camera_input(
    real: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ws: Res<maps::WorldSize>,
    settings: Res<RenderSettings>,
    mut view: ResMut<View>,
    mut drag: ResMut<Drag>,
) {
    let Ok(win) = windows.single() else { return };
    let win_px = Vec2::new(win.width(), win.height());
    let steps = &settings.view.zoom_steps;
    let cursor = win.cursor_position();
    let off = |p: Vec2| Vec2::new(p.x - win_px.x / 2.0, win_px.y / 2.0 - p.y);

    // Zoom with the wheel, around the cursor (or the centre when the cursor is off the window).
    let mut scroll = 0.0f32;
    for w in wheel.read() {
        scroll += w.y;
    }
    if scroll != 0.0 {
        let dir = if scroll > 0.0 { 1 } else { -1 };
        let new_px = zoom_step(steps, view.texel_px, dir);
        if new_px != view.texel_px {
            let anchor = cursor.map(off).unwrap_or(Vec2::ZERO);
            view.centre = zoom_about(view.centre, anchor, view.texel_px, new_px);
            view.texel_px = new_px;
        }
    }
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        set_zoom(&mut view, steps, 1);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        set_zoom(&mut view, steps, -1);
    }
    if keys.just_pressed(KeyCode::Home) {
        let fit = (win_px.x / ws.w as f32).min(win_px.y / ws.h as f32);
        let px = steps.iter().copied().filter(|s| *s <= fit).fold(steps[0], f32::max);
        view.texel_px = px;
        view.centre = Vec2::new(ws.w as f32, ws.h as f32) / 2.0;
    }

    // Keyboard pan: 400 screen px per second.
    let mut dir = Vec2::ZERO;
    if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
        dir.x -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
        dir.x += 1.0;
    }
    if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
        dir.y += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
        dir.y -= 1.0;
    }
    if dir != Vec2::ZERO {
        let px = view.texel_px;
        view.centre += dir.normalize() * 400.0 / px * real.delta_secs();
    }

    // Mouse: middle and right pan anywhere; left pans only once a press has become a drag.
    if let Some(c) = cursor {
        if buttons.just_pressed(MouseButton::Left) {
            drag.press = Some(c);
            drag.last = c;
            drag.active = false;
        }
        if drag.press.is_some() && buttons.pressed(MouseButton::Left) {
            if !drag.active && drag.press.map(|p| p.distance(c) > settings.view.drag_px).unwrap_or(false) {
                drag.active = true;
            }
            if drag.active {
                let d = c - drag.last;
                let px = view.texel_px;
                view.centre += Vec2::new(-d.x, d.y) / px;
            }
            drag.last = c;
        }
        if buttons.just_released(MouseButton::Left) {
            if !drag.active {
                drag.click = Some(c);
            }
            drag.press = None;
            drag.active = false;
        }
        if buttons.pressed(MouseButton::Middle) || buttons.pressed(MouseButton::Right) {
            let d = c - drag.last;
            let px = view.texel_px;
            view.centre += Vec2::new(-d.x, d.y) / px;
        }
        drag.last = c;
    }

    let size = view.size_units(win_px);
    view.centre = clamp_camera(view.centre, size, *ws);
}

fn set_zoom(view: &mut View, steps: &[f32], dir: i32) {
    view.texel_px = zoom_step(steps, view.texel_px, dir);
}

/// Copies View to the camera: its position and its scale (1 / texel_px).
pub fn camera_apply(view: Res<View>, mut cams: Query<(&mut Transform, &mut Projection), With<MainCamera>>) {
    for (mut t, mut p) in &mut cams {
        t.translation.x = view.centre.x;
        t.translation.y = view.centre.y;
        if let Projection::Orthographic(o) = p.as_mut() {
            o.scale = 1.0 / view.texel_px;
        }
    }
}

/// Bevy units under a window pixel.
pub fn cursor_to_units(view: &View, win_px: Vec2, cursor: Vec2) -> Vec2 {
    let off = Vec2::new(cursor.x - win_px.x / 2.0, win_px.y / 2.0 - cursor.y);
    view.centre + off / view.texel_px
}
