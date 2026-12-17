//! Creatures, corpses and poop as plain coloured rect sprites on their sim entities. The drawn position is
//! lerped between the start and end of the last tick, so motion is smooth between the 30 Hz ticks.

use bevy::prelude::*;
use bevy_time::Fixed;
use ln_core::{footprint_side, Layer, Render, Transform2, Vec2};
use maps::{MapStatic, WorldSize};

use crate::app::GameSettings;
use crate::statics::tint;
use crate::view::world_to_screen;

/// Position at the start of the current tick (set in FixedFirst, before count_tick).
#[derive(Component, Clone, Copy, Debug)]
pub struct PrevPos(pub Vec2);

/// Tag on sim entities that got a sprite.
#[derive(Component)]
pub struct GameSprite;

/// Position between two ticks: alpha 0 gives prev, 1 gives cur.
pub fn lerp_pos(prev: Vec2, cur: Vec2, alpha: f32) -> Vec2 {
    prev + (cur - prev) * alpha
}

/// The z of a sprite on a layer: its layer index, plus 0.5 to 0.9 by its draw order (Render::order), so it draws
/// above the layer texture below it, and a higher order draws on top within the layer.
pub fn sprite_z(layer: Layer, order: u8) -> f32 {
    layer.index() as f32 + 0.5 + order as f32 / 255.0 * 0.4
}

fn colour_of(c: [u8; 4]) -> Color {
    Color::srgba_u8(c[0], c[1], c[2], c[3])
}

/// A sprite's colour: tinted, and on Crowd / HigherGrass faded by the Layer slider (below 0).
fn sprite_colour(r: &Render, layer: Layer, game: &GameSettings, min_alpha: f32) -> Color {
    let mut c = tint(r.color(), layer, game.lower_dim);
    if matches!(layer, Layer::Crowd | Layer::HigherGrass) {
        let (upper, _) = crate::control::layer_alphas(game.layer_view, min_alpha);
        c[3] = (c[3] as f32 * upper).round() as u8;
    }
    colour_of(c)
}

/// Gives every new sim entity with a Transform2 (and no MapStatic) a Sprite, a Transform and a PrevPos.
pub fn attach_sprites(
    mut cmd: Commands,
    game: Res<GameSettings>,
    settings: Res<crate::render_cfg::RenderSettings>,
    q: Query<(Entity, &Transform2, &Render), (Added<Transform2>, Without<MapStatic>, Without<GameSprite>)>,
) {
    for (e, t, r) in &q {
        let side = footprint_side(t.size) as f32;
        let sprite = Sprite {
            color: sprite_colour(r, t.layer, &game, settings.colours.layer_min_alpha),
            custom_size: Some(Vec2::splat(side)),
            ..default()
        };
        cmd.entity(e).insert((sprite, Transform::default(), PrevPos(t.pos), GameSprite));
    }
}

/// FixedFirst: the position before this tick.
pub fn store_prev(mut q: Query<(&Transform2, &mut PrevPos), With<GameSprite>>) {
    for (t, mut p) in &mut q {
        p.0 = t.pos;
    }
}

/// PostUpdate, before transform propagation: moves each sprite to its lerped position and sets its colour when
/// Render, the layer or the render settings changed.
pub fn interpolate_sprites(
    fixed: Res<Time<Fixed>>,
    ws: Res<WorldSize>,
    game: Res<GameSettings>,
    settings: Res<crate::render_cfg::RenderSettings>,
    mut q: Query<(&Transform2, &PrevPos, Ref<Render>, &mut Transform, &mut Sprite), With<GameSprite>>,
) {
    let alpha = fixed.overstep_fraction().clamp(0.0, 1.0);
    let settings_changed = game.is_changed();
    for (t, prev, r, mut tr, mut sprite) in &mut q {
        let p = world_to_screen(lerp_pos(prev.0, t.pos, alpha), *ws);
        tr.translation = Vec3::new(p.x, p.y, sprite_z(t.layer, r.order()));
        if r.is_changed() || settings_changed || r.is_added() {
            sprite.color = sprite_colour(&r, t.layer, &game, settings.colours.layer_min_alpha);
        }
    }
}
