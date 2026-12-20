//! The chosen creature and the square around it.

use bevy::prelude::*;
use ln_core::{footprint_side, Vec2};

use crate::render_cfg::RenderSettings;
use crate::view::View;

/// The selected creature (a sim entity with Stats), if any.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct Selected(pub Option<Entity>);

/// The nearest body under the point: its distance must be within half its side, or within `min_r` for small bodies.
/// Positions and sizes in the same unit.
pub fn pick<T>(at: Vec2, min_r: f32, bodies: impl Iterator<Item = (T, Vec2, f32)>) -> Option<T> {
    let mut best: Option<(T, f32)> = None;
    for (id, pos, side) in bodies {
        let d = pos.distance(at);
        if d <= (side / 2.0).max(min_r) && best.as_ref().is_none_or(|b| d < b.1) {
            best = Some((id, d));
        }
    }
    best.map(|b| b.0)
}

/// A square around the selected creature, at least 20 screen px wide.
pub fn draw_frame(
    mut gizmos: Gizmos,
    settings: Res<RenderSettings>,
    view: Res<View>,
    selected: Res<Selected>,
    bodies: Query<(&Transform, &ln_core::Transform2)>,
) {
    let Some((tr, t)) = selected.0.and_then(|e| bodies.get(e).ok()) else { return };
    let (r, g, b) = settings.colours.select_ring;
    let side = (footprint_side(t.size) as f32 * 1.15).max(20.0 / view.texel_px);
    gizmos.rect_2d(Isometry2d::from_translation(tr.translation.truncate()), Vec2::splat(side), Color::srgb_u8(r, g, b));
}
