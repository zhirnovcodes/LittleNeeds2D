//! The pictures of plants and poop. A plant is drawn as scattered 2 x 2 spots and a poop as a ragged blob with notches and
//! a hole, instead of the full square the simulation uses. Each thing keeps its own random shape: one of 64 pictures, in
//! one of 8 turns and flips. Only the drawing uses this; the simulation never sees it.

use bevy::prelude::*;
use ln_core::{Layer, Render, SimRng};
use maps::cover::fmix32;
use maps::{BlobShape, StillIndex, TexRect, WorldSize};

use crate::app::{GameSettings, LayerSprite};
use crate::render_cfg::RenderSettings;
use crate::statics::{new_image, tint};
use crate::view::View;

/// Pixels per picture side.
pub const PX: usize = 16;
/// Pictures per kind (a square number: the sheet is ROW x ROW).
const COUNT: usize = ROW * ROW;
const ROW: usize = 8;
/// A picture in the sheet has an empty border of 1 px, so its neighbours never show.
const CELL: usize = PX + 2;
/// From this zoom (screen px per cell) plants are drawn one by one; below it they are too small, and the layer textures
/// show them.
pub const GRASS_ZOOM: f32 = 2.5;

/// One picture: true where it is painted, row 0 at the top.
pub type Mask = [[bool; PX]; PX];

/// Scattered 2 x 2 spots, never touching each other, the corners left free.
pub fn grass_mask(seed: u64) -> Mask {
    let mut rng = SimRng::from_seed(seed);
    let mut spots: Vec<(i32, i32)> = Vec::new();
    for _ in 0..300 {
        let (x, y) = (rng.range_u32(0, PX as u32 - 1) as i32, rng.range_u32(0, PX as u32 - 1) as i32);
        let (dx, dy) = (x as f32 - 7.0, y as f32 - 7.0);
        let free = spots.iter().all(|s| (s.0 - x).abs() >= 3 || (s.1 - y).abs() >= 3);
        if spots.len() < 14 && free && dx * dx + dy * dy <= 72.0 {
            spots.push((x, y));
        }
    }
    let mut m = [[false; PX]; PX];
    for (x, y) in spots {
        for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            m[(y + j) as usize][(x + i) as usize] = true;
        }
    }
    m
}

/// A blob with a ragged outline, 2 or 3 notches cut from its sides, and a small hole.
pub fn poop_mask(seed: u64) -> Mask {
    let mut rng = SimRng::from_seed(seed);
    let shape = BlobShape { seed: rng.next_u32(), rough: 70 };
    let n = PX as i32;
    let fp = TexRect { x0: 0, y0: 0, x1: n, y1: n };
    let mut m = [[false; PX]; PX];
    for (x, y) in fp.cells() {
        m[y as usize][x as usize] = shape.depth(fp, x, y).is_some();
    }
    let mut clear = |x0: i32, y0: i32, w: i32, h: i32| {
        for (x, y) in (TexRect { x0, y0, x1: x0 + w, y1: y0 + h }).cells() {
            if fp.contains(x, y) {
                m[y as usize][x as usize] = false;
            }
        }
    };
    let first = rng.range_u32(0, 4);
    for k in 0..rng.range_u32(2, 4) {
        let at = rng.range_u32(4, 11) as i32;
        let deep = rng.range_u32(4, 6) as i32;
        match (first + k) % 4 {
            0 => clear(at, 0, 2, deep),
            1 => clear(n - deep, at, deep, 2),
            2 => clear(at, n - deep, 2, deep),
            _ => clear(0, at, deep, 2),
        }
    }
    clear(rng.range_u32(6, 10) as i32, rng.range_u32(6, 9) as i32, 1, 2);
    m
}

/// The picture number and the turn (0 to 7: bit 0 flips x, bit 1 flips y, bit 2 turns a quarter) of a thing.
pub fn pick(e: Entity) -> (usize, u32) {
    let h = fmix32(e.index_u32() ^ e.generation().to_bits().wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995);
    (h as usize % COUNT, h >> 29)
}

/// The sheets, and how much of a picture's sixteenths the layer textures need.
#[derive(Resource)]
pub struct Shapes {
    grass: Vec<Mask>,
    grass_sheet: Handle<Image>,
    poop_sheet: Handle<Image>,
}

fn sheet(masks: &[Mask], images: &mut Assets<Image>) -> Handle<Image> {
    let side = ROW * CELL;
    let mut px = vec![0u8; side * side * 4];
    for (i, m) in masks.iter().enumerate() {
        let (x0, y0) = (i % ROW * CELL + 1, i / ROW * CELL + 1);
        for (y, row) in m.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                let p = ((y0 + y) * side + x0 + x) * 4;
                // White, so the sprite's colour tints it; the empty part is see-through white.
                px[p..p + 4].copy_from_slice(&[255, 255, 255, if on { 255 } else { 0 }]);
            }
        }
    }
    images.add(new_image(WorldSize { w: side as u32, h: side as u32 }, px))
}

impl FromWorld for Shapes {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let grass: Vec<Mask> = (0..COUNT as u64).map(grass_mask).collect();
        let poop: Vec<Mask> = (0..COUNT as u64).map(poop_mask).collect();
        let grass_sheet = sheet(&grass, &mut images);
        Self { grass, grass_sheet, poop_sheet: sheet(&poop, &mut images) }
    }
}

fn dress(sprite: &mut Sprite, image: &Handle<Image>, e: Entity) -> Quat {
    let (i, turn) = pick(e);
    let min = Vec2::new((i % ROW * CELL + 1) as f32, (i / ROW * CELL + 1) as f32);
    if sprite.image != *image {
        sprite.image = image.clone();
    }
    sprite.rect = Some(Rect::from_corners(min, min + Vec2::splat(PX as f32)));
    sprite.flip_x = turn & 1 != 0;
    sprite.flip_y = turn & 2 != 0;
    Quat::from_rotation_z(if turn & 4 != 0 { std::f32::consts::FRAC_PI_2 } else { 0.0 })
}

impl Shapes {
    /// Gives a poop's sprite its shape. Returns its rotation.
    pub fn poop(&self, sprite: &mut Sprite, e: Entity) -> Quat {
        dress(sprite, &self.poop_sheet, e)
    }

    /// Painted share of the cell (x, y) of a plant drawn over `side` x `side` cells, for the layer textures.
    pub fn grass_share(&self, e: Entity, side: i32, x: i32, y: i32) -> f32 {
        let m = &self.grass[pick(e).0];
        let n = PX as i32;
        let span = |i: i32| (i * n / side)..((i + 1) * n / side).max(i * n / side + 1);
        let (mut on, mut all) = (0, 0);
        for j in span(y) {
            for i in span(x) {
                on += m[j as usize][i as usize] as u32;
                all += 1;
            }
        }
        on as f32 / all as f32
    }
}

/// One of the sprites that show the plants near the view. They are reused for other plants as the view moves.
#[derive(Component)]
pub struct GrassSprite;

/// What the grass sprites were last set for: the chunks in view, and the index's look_version.
type Shown = ((i32, i32, i32, i32), u64);

/// Update, after the camera: shows the plants of the chunks in view as sprites when the zoom is close enough, and the
/// grass layer textures when it is not. Sprites are touched only when the chunks in view or a plant changed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn draw_grass(
    mut cmd: Commands,
    view: Res<View>,
    ws: Res<WorldSize>,
    index: Res<StillIndex>,
    shapes: Res<Shapes>,
    game: Res<GameSettings>,
    settings: Res<RenderSettings>,
    windows: Query<&Window>,
    plants: Query<&Render>,
    mut textures: Query<(&LayerSprite, &mut Visibility), Without<GrassSprite>>,
    mut pool: Query<(&mut Sprite, &mut Transform, &mut Visibility), With<GrassSprite>>,
    mut ids: Local<Vec<Entity>>,
    mut last: Local<Option<Shown>>,
) {
    let close = view.texel_px >= GRASS_ZOOM;
    for (l, mut v) in &mut textures {
        if l.0.is_grass() {
            v.set_if_neq(if close { Visibility::Hidden } else { Visibility::Inherited });
        }
    }
    let mut used = 0;
    if close {
        let Ok(win) = windows.single() else { return };
        let half = view.size_units(win.resolution.size()) / 2.0;
        let h = ws.h as f32;
        let chunk = |v: f32| (v / 64.0).floor() as i32;
        let (x0, x1) = (chunk(view.centre.x - half.x), chunk(view.centre.x + half.x));
        let (y0, y1) = (chunk(h - view.centre.y - half.y), chunk(h - view.centre.y + half.y));
        let now = ((x0, y0, x1, y1), index.look_version);
        if *last == Some(now) && !game.is_changed() {
            return;
        }
        *last = Some(now);
        let (upper, _) = crate::control::layer_alphas(game.layer_view, settings.colours.layer_min_alpha);
        let rect = TexRect { x0: x0 * 64, y0: y0 * 64, x1: (x1 + 1) * 64, y1: (y1 + 1) * 64 };
        for e in index.chunks_in(rect).flat_map(|c| index.at_home(c)).filter(|e| e.layer.is_grass()) {
            let Ok(r) = plants.get(e.entity) else { continue };
            let [red, green, blue, a] = tint(r.color(), e.layer, game.lower_dim);
            let fade = if e.layer == Layer::HigherGrass { game.weed_alpha * upper } else { 1.0 };
            let mut sprite = Sprite {
                color: Color::srgba_u8(red, green, blue, (a as f32 * fade).round() as u8),
                custom_size: Some(Vec2::splat(e.fp_raw.w() as f32)),
                ..default()
            };
            let rotation = dress(&mut sprite, &shapes.grass_sheet, e.entity);
            let f = e.fp_raw;
            // Between the layer texture (z = its index) and the moving sprites (+0.5), each plant at its own height.
            let z = e.layer.index() as f32 + 0.05 + (pick(e.entity).0 as f32 + r.order() as f32 * COUNT as f32) / 41_000.0;
            let place = Transform { translation: Vec3::new((f.x0 + f.x1) as f32 / 2.0, h - (f.y0 + f.y1) as f32 / 2.0, z), rotation, ..default() };
            match ids.get(used) {
                Some(&id) => {
                    if let Ok((mut s, mut t, mut v)) = pool.get_mut(id) {
                        *s = sprite;
                        *t = place;
                        v.set_if_neq(Visibility::Inherited);
                    }
                }
                None => ids.push(cmd.spawn((sprite, place, Visibility::Inherited, GrassSprite)).id()),
            }
            used += 1;
        }
    } else if last.take().is_none() {
        return; // already hidden
    }
    for &id in &ids[used..] {
        if let Ok((_, _, mut v)) = pool.get_mut(id) {
            v.set_if_neq(Visibility::Hidden);
        }
    }
}
