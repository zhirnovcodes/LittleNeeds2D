//! World <-> screen, the camera state, smooth movement, zoom and clamping. Pure functions; no window needed.
//!
//! Bevy units: 1 unit = 1 texel, y up. A metre is 10 units. Maps' row 0 is the top, so y is flipped:
//! a position (x, y) in metres is at (10 x, h - 10 y) in Bevy units.
//!
//! Input (mouse, wheel, fingers, keys) is read by ui/ui.js and arrives as commands (see ui::bridge). Commands move
//! ViewTarget; View, what the camera shows, slides to it.

use bevy::prelude::*;
use bevy_time::Real;
use ln_core::Vec2;
use maps::WorldSize;

use crate::render_cfg::RenderSettings;

/// Metres to Bevy units.
pub fn world_to_screen(pos_m: Vec2, ws: WorldSize) -> Vec2 {
    Vec2::new(pos_m.x * 10.0, ws.h as f32 - pos_m.y * 10.0)
}

/// Bevy units to metres. The inverse of world_to_screen.
pub fn screen_to_world(p: Vec2, ws: WorldSize) -> Vec2 {
    Vec2::new(p.x / 10.0, (ws.h as f32 - p.y) / 10.0)
}

/// Keeps the view centre inside the world, so every place, the edges too, can be brought to the middle of the screen.
pub fn clamp_camera(centre: Vec2, ws: WorldSize) -> Vec2 {
    centre.clamp(Vec2::ZERO, Vec2::new(ws.w as f32, ws.h as f32))
}

/// The centre after a zoom from `old_px` to `new_px` that keeps the world point under the cursor still.
/// `cursor_off_px` is the cursor's offset from the window centre, in screen pixels (y up).
pub fn zoom_about(centre: Vec2, cursor_off_px: Vec2, old_px: f32, new_px: f32) -> Vec2 {
    let under = centre + cursor_off_px / old_px;
    under - cursor_off_px / new_px
}

/// The share of the way to the target covered in `dt` seconds: 0 at dt 0, towards 1 for a long dt.
pub fn ease(speed: f32, dt: f32) -> f32 {
    1.0 - (-speed * dt.max(0.0)).exp()
}

/// What the camera shows, in Bevy units. `texel_px` is the zoom: screen px per cell.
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

    /// One smooth step towards `to`. The zoom moves by ratio, so it looks even at every zoom.
    pub fn slide(&self, to: &View, k: f32) -> View {
        let near = (to.texel_px / self.texel_px - 1.0).abs() < 1e-3;
        View {
            centre: self.centre + (to.centre - self.centre) * k,
            texel_px: if near { to.texel_px } else { self.texel_px * (to.texel_px / self.texel_px).powf(k) },
        }
    }
}

/// Where the camera is going.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ViewTarget(pub View);

impl ViewTarget {
    /// Sets the zoom (clamped to the range) and keeps the world point at `off_px` from the window centre (y up) still.
    pub fn zoom_to(&mut self, px: f32, off_px: Vec2, range: (f32, f32)) {
        if !px.is_finite() {
            return;
        }
        let new = px.clamp(range.0, range.1);
        self.0.centre = zoom_about(self.0.centre, off_px, self.0.texel_px, new);
        self.0.texel_px = new;
    }
}

/// Marks the one 2D camera.
#[derive(Component)]
pub struct MainCamera;

pub fn setup_camera(mut cmd: Commands, view: Res<View>) {
    cmd.spawn((
        Camera2d,
        MainCamera,
        // The far plane is 1000 away: low enough to keep the water (z -1) in view.
        Transform::from_xyz(view.centre.x, view.centre.y, 100.0),
        Projection::Orthographic(OrthographicProjection { scale: 1.0 / view.texel_px, ..OrthographicProjection::default_2d() }),
    ));
}

/// Keeps the target inside the world, slides View to it and copies View to the camera.
pub fn camera_apply(
    real: Res<Time<Real>>,
    ws: Res<WorldSize>,
    settings: Res<RenderSettings>,
    mut target: ResMut<ViewTarget>,
    mut view: ResMut<View>,
    mut cams: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    let inside = ViewTarget(View { centre: clamp_camera(target.0.centre, *ws), ..target.0 });
    target.set_if_neq(inside);
    let next = view.slide(&target.0, ease(settings.view.smooth, real.delta_secs()));
    view.set_if_neq(next);
    for (mut t, mut p) in &mut cams {
        t.translation.x = view.centre.x;
        t.translation.y = view.centre.y;
        if let Projection::Orthographic(o) = p.as_mut() {
            o.scale = 1.0 / view.texel_px;
        }
    }
}
