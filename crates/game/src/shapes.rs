//! The pictures of plants and poop. A plant is drawn as scattered 2 x 2 spots and a poop as a ragged blob with notches and
//! a hole, instead of the full square the simulation uses. Each thing keeps its own random shape: one of 64 pictures, in
//! one of 8 turns and flips. Only the drawing uses this; the simulation never sees it.
//!
//! Close up, the plants of each 64 x 64-cell chunk in view are painted into one picture per grass layer, so the screen
//! draws two sprites per chunk instead of one per plant: each sprite is a draw call, and WebGL pays for every one.

use bevy::prelude::*;
use ln_core::{IVec2, Layer, Render, SimRng};
use maps::cover::fmix32;
use maps::{BlobShape, StillIndex, TexRect, WorldSize};

use crate::app::{GameSettings, LayerSprite};
use crate::render_cfg::RenderSettings;
use crate::statics::{grass_shade, new_image, tint};
use crate::view::View;

/// Pixels per picture side.
pub const PX: usize = 16;
/// Pictures per kind (a square number: the sheet is ROW x ROW).
const COUNT: usize = ROW * ROW;
const ROW: usize = 8;
/// A picture in the sheet has an empty border of 1 px, so its neighbours never show.
const CELL: usize = PX + 2;
/// From this zoom (screen px per cell) plants are drawn in their shapes, chunk by chunk; below it they are too small,
/// and the layer textures show them.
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

/// The grass pictures, the poop sheet, and how much of a picture's sixteenths the layer textures need.
#[derive(Resource)]
pub struct Shapes {
    grass: Vec<Mask>,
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
        Self { poop_sheet: sheet(&poop, &mut images), grass }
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

/// The sprite of one grass layer of one chunk.
#[derive(Component)]
pub struct GrassSprite;

/// The chunks whose plants look different since their pictures were painted (note_plants adds them every tick).
#[derive(Resource, Default)]
pub struct GrassChanged(pub std::collections::HashSet<u32>);

/// Cells around a chunk that its pictures also cover: plants whose centre is in the chunk reach this far out.
const MARGIN: i32 = 8;

/// The two pictures and sprites of a chunk, [LowerGrass, HigherGrass], and the detail (px per cell) they were painted at.
struct ChunkPic {
    images: [Handle<Image>; 2],
    sprites: [Entity; 2],
    px: u32,
}

/// Chunk pictures painted per frame at most. A zoom across a detail step or a look change repaints the chunks in view a
/// few per frame, the old pictures showing until then, instead of all in one frame.
const PAINTS_PER_FRAME: usize = 3;

/// What the grass sprites show: the pictures of each chunk in view, the spare ones, the picture detail (px per cell) and
/// the look they were painted with.
#[derive(Default)]
pub struct GrassShown {
    chunks: std::collections::HashMap<u32, ChunkPic>,
    spare: Vec<ChunkPic>,
    /// Shown chunks whose plants or look changed since they were painted: repainted within the budget.
    stale: std::collections::HashSet<u32>,
    px: u32,
    look: Option<(f32, f32, f32)>,
}

/// Picture detail for a zoom: 4 px per cell, 8 from zoom 6. Capped at 8: closer in, the pixel art is only stretched, and a
/// 16 px picture is four times the painting.
fn detail(zoom: f32) -> u32 {
    if zoom < 6.0 { 4 } else { 8 }
}

impl Shapes {
    /// Paints a plant's picture over `fp` (cells) into a chunk picture of `side` px whose corner is the cell `at`, with
    /// `px` px per cell. Its turn and flips come from the entity, as for every shape. Each cell's colour is `shade(cell)`.
    #[allow(clippy::too_many_arguments)]
    fn paint_grass(&self, buf: &mut [[u8; 4]], side: usize, at: IVec2, px: u32, e: Entity, fp: TexRect, shade: impl Fn(i32, i32) -> [u8; 4]) {
        let (pic, turn) = pick(e);
        let m = &self.grass[pic];
        let n = fp.w().max(1) as usize * px as usize;
        let (x0, y0) = ((fp.x0 - at.x) * px as i32, (fp.y0 - at.y) * px as i32);
        // The colour of the last cell asked for: shade() runs once per cell, not once per pixel.
        let mut last: Option<((i32, i32), [u8; 4])> = None;
        for dy in 0..n {
            let y = y0 + dy as i32;
            if y < 0 || y >= side as i32 {
                continue;
            }
            for dx in 0..n {
                let x = x0 + dx as i32;
                if x < 0 || x >= side as i32 {
                    continue;
                }
                let (mut u, mut v) = (dx * PX / n, dy * PX / n);
                if turn & 4 != 0 {
                    (u, v) = (v, PX - 1 - u);
                }
                if turn & 1 != 0 {
                    u = PX - 1 - u;
                }
                if turn & 2 != 0 {
                    v = PX - 1 - v;
                }
                if m[v][u] {
                    let cell = (at.x + x / px as i32, at.y + y / px as i32);
                    let colour = match last {
                        Some((c, col)) if c == cell => col,
                        _ => {
                            let col = shade(cell.0, cell.1);
                            last = Some((cell, col));
                            col
                        }
                    };
                    buf[y as usize * side + x as usize] = colour;
                }
            }
        }
    }
}

/// Update, after the camera: close up, shows the plants of the chunks in view as one picture per chunk and grass layer;
/// from afar, the grass layer textures. A chunk's pictures are painted when it comes into view or a plant in it changed.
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
    mut images: ResMut<Assets<Image>>,
    mut changed: ResMut<GrassChanged>,
    mut textures: Query<(&LayerSprite, &mut Visibility), Without<GrassSprite>>,
    mut pool: Query<(&mut Sprite, &mut Transform, &mut Visibility), With<GrassSprite>>,
    mut shown: Local<GrassShown>,
) {
    let close = view.texel_px >= GRASS_ZOOM;
    for (l, mut v) in &mut textures {
        if l.0.is_grass() {
            v.set_if_neq(if close { Visibility::Hidden } else { Visibility::Inherited });
        }
    }
    let changed = std::mem::take(&mut changed.0);
    let hide = |shown: &mut GrassShown, c: u32, pool: &mut Query<(&mut Sprite, &mut Transform, &mut Visibility), With<GrassSprite>>| {
        if let Some(pic) = shown.chunks.remove(&c) {
            for id in pic.sprites {
                if let Ok((_, _, mut v)) = pool.get_mut(id) {
                    v.set_if_neq(Visibility::Hidden);
                }
            }
            shown.spare.push(pic);
        }
    };
    let Some(win) = windows.single().ok().filter(|_| close) else {
        for c in shown.chunks.keys().copied().collect::<Vec<_>>() {
            hide(&mut shown, c, &mut pool);
        }
        return;
    };
    let px = detail(view.texel_px);
    if px != shown.px {
        // Another detail: the shown pictures stay until they are repainted (stale); spares of the old size go.
        for pic in std::mem::take(&mut shown.spare) {
            if pic.px == px {
                shown.spare.push(pic);
            } else {
                pic.sprites.into_iter().for_each(|id| cmd.entity(id).despawn());
            }
        }
        shown.px = px;
    }
    let half = view.size_units(win.resolution.size()) / 2.0;
    let h = ws.h as f32;
    let cells = |a: f32, b: f32| (a.floor() as i32 - MARGIN, b.ceil() as i32 + MARGIN);
    let (x0, x1) = cells(view.centre.x - half.x, view.centre.x + half.x);
    let (y0, y1) = cells(h - view.centre.y - half.y, h - view.centre.y + half.y);
    let in_view: std::collections::HashSet<u32> = index.chunks_in(TexRect { x0, y0, x1, y1 }).collect();
    let (upper, _) = crate::control::layer_alphas(game.layer_view, settings.colours.layer_min_alpha);
    let look = (game.lower_dim, game.weed_alpha, upper);
    let all = shown.look != Some(look);
    shown.look = Some(look);
    let gone: Vec<u32> = shown.chunks.keys().copied().filter(|c| !in_view.contains(c)).collect();
    for c in gone {
        hide(&mut shown, c, &mut pool);
        shown.stale.remove(&c);
    }
    let restale: Vec<u32> =
        shown.chunks.iter().filter(|(c, pic)| all || pic.px != px || changed.contains(c)).map(|(c, _)| *c).collect();
    shown.stale.extend(restale);
    // Chunks that came into view first (they show nothing yet), then stale ones; at most PAINTS_PER_FRAME.
    let mut todo_chunks: Vec<u32> = in_view.iter().copied().filter(|c| !shown.chunks.contains_key(c)).collect();
    todo_chunks.sort_unstable();
    let mut stale: Vec<u32> = shown.stale.iter().copied().collect();
    stale.sort_unstable();
    todo_chunks.extend(stale);
    todo_chunks.truncate(PAINTS_PER_FRAME);
    for c in todo_chunks {
        shown.stale.remove(&c);
        let area = index.rect(c).expand(MARGIN);
        let side = area.w() as usize * px as usize;
        let mut bufs = [vec![[0u8; 4]; side * side], vec![[0u8; 4]; side * side]];
        let mut todo: Vec<_> = index
            .at_home(c)
            .filter(|e| e.layer.is_grass())
            .filter_map(|e| Some((e, plants.get(e.entity).ok()?)))
            .map(|(e, r)| (r.order(), pick(e.entity).0, e))
            .collect();
        todo.sort_by_key(|(order, pic, ..)| (*order, *pic));
        for (_, _, e) in todo {
            let i = (e.layer == Layer::HigherGrass) as usize;
            let (layer, dim) = (e.layer, game.lower_dim);
            let shade = |x: i32, y: i32| {
                let mut c = tint(grass_shade(layer, x, y), layer, dim);
                c[3] = 255;
                c
            };
            shapes.paint_grass(&mut bufs[i], side, IVec2::new(area.x0, area.y0), px, e.entity, e.fp_raw, shade);
        }
        let place = |i: usize| {
            let z = [Layer::LowerGrass, Layer::HigherGrass][i].index() as f32 + 0.05;
            Transform::from_xyz((area.x0 + area.x1) as f32 / 2.0, h - (area.y0 + area.y1) as f32 / 2.0, z)
        };
        let alpha = [1.0, game.weed_alpha * upper];
        let size = WorldSize { w: side as u32, h: side as u32 };
        // Its own picture when it has one (repainted in place), else a spare; a picture of another size gets new images.
        let mut reuse = shown.chunks.remove(&c).or_else(|| shown.spare.pop());
        if let Some(pic) = reuse.as_mut().filter(|pic| pic.px != px) {
            pic.images = [0, 1].map(|i| images.add(new_image(size, bufs[i].as_flattened().to_vec())));
            pic.px = px;
            for i in 0..2 {
                if let Ok((mut s, _, _)) = pool.get_mut(pic.sprites[i]) {
                    s.image = pic.images[i].clone();
                }
            }
        }
        let pic = match reuse {
            Some(pic) => {
                for i in 0..2 {
                    if let Some(mut img) = images.get_mut(&pic.images[i]) {
                        img.data = Some(bufs[i].as_flattened().to_vec());
                    }
                    if let Ok((mut s, mut t, mut v)) = pool.get_mut(pic.sprites[i]) {
                        *t = place(i);
                        if s.color.alpha() != alpha[i] {
                            s.color = Color::srgba(1.0, 1.0, 1.0, alpha[i]);
                        }
                        v.set_if_neq(Visibility::Inherited);
                    }
                }
                pic
            }
            None => {
                let images = [0, 1].map(|i| images.add(new_image(size, bufs[i].as_flattened().to_vec())));
                let sprites = [0, 1].map(|i| {
                    let sprite = Sprite {
                        image: images[i].clone(),
                        color: Color::srgba(1.0, 1.0, 1.0, alpha[i]),
                        custom_size: Some(Vec2::splat(area.w() as f32)),
                        ..default()
                    };
                    cmd.spawn((sprite, place(i), Visibility::Inherited, GrassSprite)).id()
                });
                ChunkPic { images, sprites, px }
            }
        };
        shown.chunks.insert(c, pic);
    }
}
