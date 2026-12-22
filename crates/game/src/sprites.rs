//! Creatures and their corpses with their picture (from the creatures crate) tinted in their own colour, at the texture
//! LOD that fits the zoom down to the 4 px one; poop with a ragged shape (shapes.rs). The drawn position is
//! lerped between the start and end of the last tick, so motion is smooth between the 30 Hz ticks.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use bevy_time::{Fixed, Real};
use dna::{Species, SpeciesId, SpeciesRegistry};
use ln_core::{footprint_side, Layer, Lod, Render, Transform2, Vec2};
use stats::Stats;
use maps::{MapStatic, WorldSize};

use sim::lifecycle::{Poop, Remains};

use crate::app::GameSettings;
use crate::shapes::Shapes;
use crate::statics::tint;
use crate::view::{ease, world_to_screen, View};

/// Position at the start of the current tick (set in FixedFirst, before count_tick).
#[derive(Component, Clone, Copy, Debug)]
pub struct PrevPos(pub Vec2);

/// Tag on sim entities that got a sprite.
#[derive(Component)]
pub struct GameSprite;

/// A creature's pictures: 32, 16 and 4 px (the 4 px one in the middle of an 8 px frame, so it covers half the body).
#[derive(Component, Clone)]
pub struct Look([Handle<Image>; 3]);

/// The pictures made so far, by creature type.
#[derive(Resource, Default)]
pub struct LookCache(HashMap<String, Option<Look>>);

/// Below this many screen px a creature gets the 4 px picture.
const TINY_PX: f32 = 12.0;
/// Below this many screen px the 16 px picture is used.
const SMALL_PX: f32 = 24.0;
/// How fast a picture turns to the creature's facing (rate of an exponential, per real second).
const TURN: f32 = 10.0;

/// The creature type whose picture a species uses: its own name, or for a species born in the pond its first ancestor's.
pub fn creature_type(reg: &SpeciesRegistry, mut id: SpeciesId) -> Option<&str> {
    for _ in 0..=reg.len() {
        let info = reg.get(id)?;
        match info.parents {
            Some((mother, _)) => id = mother,
            None => return Some(&info.name),
        }
    }
    None
}

fn load_look(name: &str, images: &mut Assets<Image>) -> Option<Look> {
    let mut get = |lod: Lod| -> Option<Handle<Image>> {
        let s = creatures::at_lod(name, 0, lod)?;
        Some(images.add(crate::statics::new_image(WorldSize { w: s.side, h: s.side }, s.px.concat())))
    };
    Some(Look([get(Lod(2))?, get(Lod(1))?, get(Lod(0))?]))
}

/// The picture is drawn facing up; a body facing 0 looks along +x, and cell space has y down.
fn turn_of(rot: f32) -> Quat {
    Quat::from_rotation_z(-rot - FRAC_PI_2)
}

/// Position between two ticks: alpha 0 gives prev, 1 gives cur.
pub fn lerp_pos(prev: Vec2, cur: Vec2, alpha: f32) -> Vec2 {
    prev + (cur - prev) * alpha
}

/// The z of a sprite on a layer: its layer index, plus 0.5 to 0.9 by its draw order (Render::order), so it draws
/// above the layer texture below it, and a higher order draws on top within the layer.
pub fn sprite_z(layer: Layer, order: u8) -> f32 {
    layer.index() as f32 + 0.5 + order as f32 / 255.0 * 0.4
}

/// The drawn side of a body of `size`: its footprint square, in texels. The one rule for a creature and its corpse.
pub fn sprite_size(size: f32) -> Vec2 {
    Vec2::splat(footprint_side(size) as f32)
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

/// Gives every new sim entity with a Transform2 (and no MapStatic) a Sprite, a Transform and a PrevPos; a living
/// creature and a corpse (Remains) also get the pictures of their creature type.
pub fn attach_sprites(
    mut cmd: Commands,
    game: Res<GameSettings>,
    settings: Res<crate::render_cfg::RenderSettings>,
    registry: Res<SpeciesRegistry>,
    mut cache: ResMut<LookCache>,
    mut images: ResMut<Assets<Image>>,
    shapes: Res<Shapes>,
    q: Query<
        (Entity, &Transform2, &Render, Option<&Species>, Option<&Remains>, Has<Stats>, Has<Poop>),
        (Added<Transform2>, Without<MapStatic>, Without<GameSprite>),
    >,
) {
    for (e, t, r, species, remains, alive, poop) in &q {
        let mut sprite = Sprite {
            color: sprite_colour(r, t.layer, &game, settings.colours.layer_min_alpha),
            custom_size: Some(sprite_size(t.size)),
            ..default()
        };
        let turn = if poop { shapes.poop(&mut sprite, e) } else { turn_of(t.rot) };
        let start = Transform::from_rotation(turn);
        cmd.entity(e).insert((sprite, start, PrevPos(t.pos), GameSprite));
        let id = species.filter(|_| alive).map(|s| s.0).or(remains.map(|r| r.0));
        let Some(name) = id.and_then(|id| creature_type(&registry, id)) else { continue };
        if !cache.0.contains_key(name) {
            cache.0.insert(name.to_string(), load_look(name, &mut images));
        }
        if let Some(Some(look)) = cache.0.get(name) {
            cmd.entity(e).insert(look.clone());
        }
    }
}

/// FixedFirst: the position before this tick.
pub fn store_prev(mut q: Query<(&Transform2, &mut PrevPos), With<GameSprite>>) {
    for (t, mut p) in &mut q {
        p.0 = t.pos;
    }
}

/// PostUpdate, before transform propagation: moves and turns each sprite, picks its picture for the zoom, and sets its colour when
/// Render, the layer or the render settings changed.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn interpolate_sprites(
    real: Res<Time<Real>>,
    view: Res<View>,
    fixed: Res<Time<Fixed>>,
    ws: Res<WorldSize>,
    game: Res<GameSettings>,
    settings: Res<crate::render_cfg::RenderSettings>,
    mut q: Query<(&Transform2, &PrevPos, Ref<Render>, &mut Transform, &mut Sprite, Option<&Look>), With<GameSprite>>,
) {
    let turn = ease(TURN, real.delta_secs());
    let alpha = fixed.overstep_fraction().clamp(0.0, 1.0);
    let settings_changed = game.is_changed();
    for (t, prev, r, mut tr, mut sprite, look) in &mut q {
        let p = world_to_screen(lerp_pos(prev.0, t.pos, alpha), *ws);
        tr.translation = Vec3::new(p.x, p.y, sprite_z(t.layer, r.order()));
        if let Some(Look([big, small, tiny])) = look {
            // A creature grows (and shrinks) with its age: the sprite follows Transform2.size, so a corpse, which keeps
            // the size at death, looks exactly like the creature did.
            let want = Some(sprite_size(t.size));
            if sprite.custom_size != want {
                sprite.custom_size = want;
            }
            let px = footprint_side(t.size) as f32 * view.texel_px;
            let image = if px < TINY_PX {
                tiny
            } else if px < SMALL_PX {
                small
            } else {
                big
            };
            if sprite.image != *image {
                sprite.image = image.clone();
            }
            tr.rotation = tr.rotation.slerp(turn_of(t.rot), turn);
        }
        if r.is_changed() || settings_changed || r.is_added() {
            sprite.color = sprite_colour(&r, t.layer, &game, settings.colours.layer_min_alpha);
        }
    }
}
