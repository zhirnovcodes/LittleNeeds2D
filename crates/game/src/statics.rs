//! Static layers: four RGBA pictures of the world, one per layer, with one texel per cell. The rocks are painted again when
//! a rock changed; the plants only in the 64 x 64-cell chunks where one changed. The corner map reads the pictures; the
//! screen shows the plants' ones only from afar, because close up shapes.rs draws the plants one by one.

use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageSampler};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use ln_core::{Layer, Render, Rgba8, TexRect, Transform2};
use maps::still::{StillIndex, StillMaps, LOOK};
use maps::{footprint_raw, BlobShape, MapStatic, StaticBase, WorldSize};

use crate::app::GameSettings;
use crate::shapes::{Shapes, GRASS_ZOOM};
use crate::view::View;

/// One RGBA texel per cell, row-major, row 0 first.
pub type Buffer = Vec<[u8; 4]>;

/// Rgb × lower_dim on Ground and LowerGrass; Crowd and HigherGrass keep full colour. Alpha is unchanged.
pub fn tint(c: Rgba8, layer: Layer, lower_dim: f32) -> [u8; 4] {
    match layer {
        Layer::Ground | Layer::LowerGrass => {
            let k = |v: u8| (v as f32 * lower_dim).round().clamp(0.0, 255.0) as u8;
            [k(c.r), k(c.g), k(c.b), c.a]
        }
        _ => [c.r, c.g, c.b, c.a],
    }
}

/// Texels per side of the shade texture: one small tiling Perlin texture, baked once, that rocks and grass both sample.
pub const SHADE_SIDE: usize = 64;

/// Integer hash of a lattice point, wrapped to `period` so the texture tiles.
fn lattice(x: i32, y: i32, period: i32) -> u32 {
    let (x, y) = (x.rem_euclid(period) as u32, y.rem_euclid(period) as u32);
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ 0x2545_f491;
    h ^= h >> 13;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^ (h >> 16)
}

/// Tiling 2D Perlin noise at p (in lattice units), period `period` lattice cells.
fn tiled_perlin(p: Vec2, period: i32) -> f32 {
    let g = |h: u32, dx: f32, dy: f32| {
        let a = (h & 15) as f32 * std::f32::consts::TAU / 16.0;
        a.cos() * dx + a.sin() * dy
    };
    let (fx, fy) = (p.x.floor(), p.y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (dx, dy) = (p.x - fx, p.y - fy);
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (fade(dx), fade(dy));
    let n00 = g(lattice(ix, iy, period), dx, dy);
    let n10 = g(lattice(ix + 1, iy, period), dx - 1.0, dy);
    let n01 = g(lattice(ix, iy + 1, period), dx, dy - 1.0);
    let n11 = g(lattice(ix + 1, iy + 1, period), dx - 1.0, dy - 1.0);
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    a + (b - a) * v
}

/// The shade texture, baked on first use: SHADE_SIDE² values in -1..=1, two octaves (a lattice cell every 16 and every 4
/// texels), stretched so the largest magnitude is 1. It tiles, so any position, scale and turn can sample it.
fn shade_texture() -> &'static [f32] {
    static TEX: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    TEX.get_or_init(|| {
        let n = SHADE_SIDE as i32;
        let mut v: Vec<f32> = (0..n * n)
            .map(|i| {
                let p = Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
                0.7 * tiled_perlin(p / 16.0, n / 16) + 0.3 * tiled_perlin(p / 4.0, n / 4)
            })
            .collect();
        let max = v.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
        v.iter_mut().for_each(|x| *x /= max);
        v
    })
}

/// The shade texture at a cell: the cell turned by `turn` radians and divided by `cells` (cells per texel), nearest texel,
/// wrapped. -1..=1.
pub fn shade_at(x: i32, y: i32, cells: f32, turn: f32) -> f32 {
    let p = Vec2::from_angle(turn).rotate(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)) / cells;
    let n = SHADE_SIDE as i32;
    let (tx, ty) = ((p.x.floor() as i32).rem_euclid(n), (p.y.floor() as i32).rem_euclid(n));
    shade_texture()[(ty * n + tx) as usize]
}

/// Rocks read the shade texture at 3 cells per texel, unturned.
const ROCK_CELLS: f32 = 3.0;
/// Grass reads the same texture at 2 cells per texel, turned 37 degrees, so its patches do not line up with the rocks'.
const GRASS_CELLS: f32 = 2.0;
const GRASS_TURN: f32 = 0.6458;

/// The grey of one rock cell: the rock colour's mean, times 0.65..1.35 from the shade texture, so every rock is mottled
/// in patches of a few cells. Fixed by position: painted once with the picture. The top of a tall rock (Crowd) is a
/// third lighter than its foot.
pub fn rock_shade(c: Rgba8, layer: Layer, x: i32, y: i32) -> Rgba8 {
    let top = if layer == Layer::Crowd { 1.3 } else { 1.0 };
    let k = (1.0 + 0.35 * shade_at(x, y, ROCK_CELLS, 0.0)) * top;
    let g = ((c.r as f32 + c.g as f32 + c.b as f32) / 3.0 * k).round().clamp(0.0, 255.0) as u8;
    Rgba8::new(g, g, g, c.a)
}

/// The colour of one grass cell: a dark green, 0.65..1.35 as bright by the same shade texture as the rocks at another
/// scale and turn, whatever the kind or age; the part of a tall plant on HigherGrass a quarter lighter. Display only: the
/// sim and vision keep the plants' own colours.
pub fn grass_shade(layer: Layer, x: i32, y: i32) -> Rgba8 {
    const BASE: (f32, f32, f32) = (28.0, 88.0, 36.0);
    let top = if layer == Layer::HigherGrass { 1.25 } else { 1.0 };
    let k = (1.0 + 0.35 * shade_at(x, y, GRASS_CELLS, GRASS_TURN)) * top;
    let c = |v: f32| (v * k).round().clamp(0.0, 255.0) as u8;
    Rgba8::new(c(BASE.0), c(BASE.1), c(BASE.2), 255)
}

/// Paints the rocks of one layer into its picture, in greys by position (rock_shade). A rock with a BlobShape paints
/// only the cells inside its outline. A higher draw order paints last (on top).
fn paint_rocks<'a>(
    buf: &mut Buffer,
    items: impl Iterator<Item = (&'a Transform2, &'a Render, Option<&'a BlobShape>)>,
    ws: WorldSize,
    lower_dim: f32,
) {
    buf.fill([0; 4]);
    let mut items: Vec<_> = items.collect();
    items.sort_by_key(|(_, r, _)| r.order());
    for (t, r, shape) in items {
        for (x, y) in footprint_raw(t.pos, t.size).clip(ws).cells() {
            if maps::blob_depth(shape.copied(), t.pos, t.size, x, y).is_some() {
                buf[y as usize * ws.w as usize + x as usize] = tint(rock_shade(r.color(), t.layer, x, y), t.layer, lower_dim);
            }
        }
    }
}

/// Clears one chunk of a grass layer's picture and paints its plants. The share of a cell that a plant's spots cover
/// becomes the cell's alpha.
#[allow(clippy::too_many_arguments)]
fn paint_plants(
    buf: &mut Buffer,
    layer: Layer,
    chunk: u32,
    index: &StillIndex,
    colours: &Query<&Render>,
    ws: WorldSize,
    lower_dim: f32,
    shapes: &Shapes,
) {
    let w = ws.w as usize;
    let area = index.rect(chunk);
    for y in area.y0..area.y1 {
        buf[y as usize * w + area.x0 as usize..][..area.w() as usize].fill([0; 4]);
    }
    let mut plants: Vec<_> =
        index.touching(chunk).filter(|e| e.layer == layer).filter_map(|e| Some((e, colours.get(e.entity).ok()?))).collect();
    plants.sort_by_key(|(_, r)| r.order());
    for (e, _) in plants {
        let f = e.fp_raw;
        let seen = TexRect { x0: f.x0.max(area.x0), y0: f.y0.max(area.y0), x1: f.x1.min(area.x1), y1: f.y1.min(area.y1) };
        for (x, y) in seen.cells() {
            let px = tint(grass_shade(layer, x, y), layer, lower_dim);
            let at = &mut buf[y as usize * w + x as usize];
            *at = over(px, shapes.grass_share(e.entity, f.w(), x - f.x0, y - f.y0), *at);
        }
    }
}

/// Colour `c` laid over `under` with `share` of its alpha.
pub fn over(c: [u8; 4], share: f32, under: [u8; 4]) -> [u8; 4] {
    let a = c[3] as f32 / 255.0 * share;
    let b = under[3] as f32 / 255.0 * (1.0 - a);
    if a + b <= 0.0 {
        return [0; 4];
    }
    let mix = |i: usize| ((c[i] as f32 * a + under[i] as f32 * b) / (a + b)).round() as u8;
    [mix(0), mix(1), mix(2), ((a + b) * 255.0).round() as u8]
}

/// The pictures of the four layers, the images that show them, and what is still to do.
#[derive(Resource)]
pub struct LayerTextures {
    pub images: [Handle<Image>; 4],
    /// The pictures. The images are copies, sent to the screen when they are shown.
    pub cells: [Buffer; 4],
    /// The picture changed after its image was sent.
    unsent: [bool; 4],
    /// Seconds since a plant image was sent.
    waited: f32,
    /// The StaticBase version (rocks) and lower_dim of the last painting.
    version: u64,
    lower_dim: f32,
}

/// The chunks whose plants changed since they were painted.
#[derive(Resource, Default)]
pub struct PlantChanges {
    marked: Vec<bool>,
    list: std::collections::VecDeque<u32>,
}

impl PlantChanges {
    fn add(&mut self, c: u32) {
        if self.marked.len() <= c as usize {
            self.marked.resize(c as usize + 1, false);
        }
        if !std::mem::replace(&mut self.marked[c as usize], true) {
            self.list.push_back(c);
        }
    }

    fn take(&mut self) -> Option<u32> {
        let c = self.list.pop_front()?;
        self.marked[c as usize] = false;
        Some(c)
    }
}

/// Every tick, after the maps listed the chunks they redo: remembers those whose look changed.
pub fn note_plants(still: Res<StillMaps>, mut changes: ResMut<PlantChanges>, mut sprites: ResMut<crate::shapes::GrassChanged>) {
    for &(c, what) in &still.todo {
        if what & LOOK != 0 {
            changes.add(c);
            sprites.0.insert(c);
        }
    }
}

/// An RGBA8 image with nearest sampling (crisp texels at any zoom).
pub fn new_image(ws: WorldSize, bytes: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d { width: ws.w, height: ws.h, depth_or_array_layers: 1 },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::nearest();
    img
}

/// The most chunks painted in one frame after the first.
const CHUNKS_PER_FRAME: usize = 32;
/// Seconds between two plant images sent to the screen while they are shown. One image at a time: a large one is slow.
const SEND_EVERY_S: f32 = 1.0;

/// Paints the rocks when a rock or lower_dim changed, and a few of the chunks whose plants changed. Then sends the
/// pictures that are shown and changed.
#[allow(clippy::too_many_arguments)]
pub fn repaint_statics(
    ws: Res<WorldSize>,
    base: Res<StaticBase>,
    index: Res<StillIndex>,
    real: Res<Time<bevy_time::Real>>,
    game: Res<GameSettings>,
    shapes: Res<Shapes>,
    view: Res<View>,
    mut changes: ResMut<PlantChanges>,
    mut tex: ResMut<LayerTextures>,
    mut images: ResMut<Assets<Image>>,
    rocks: Query<(&Transform2, &Render, Option<&BlobShape>), With<MapStatic>>,
    colours: Query<&Render>,
) {
    let (tex, ws, dim) = (&mut *tex, *ws, game.lower_dim);
    let all = tex.lower_dim != dim;
    if all || tex.version != base.version {
        for l in Layer::ALL.into_iter().filter(|l| !l.is_grass()) {
            paint_rocks(&mut tex.cells[l.index()], rocks.iter().filter(|(t, ..)| t.layer == l), ws, dim);
            tex.unsent[l.index()] = true;
        }
        tex.version = base.version;
    }
    if all {
        (0..index.chunks()).for_each(|c| changes.add(c));
        tex.lower_dim = dim;
    }
    for _ in 0..if all { usize::MAX } else { CHUNKS_PER_FRAME } {
        let Some(c) = changes.take() else { break };
        for l in Layer::ALL.into_iter().filter(|l| l.is_grass()) {
            paint_plants(&mut tex.cells[l.index()], l, c, &index, &colours, ws, dim, &shapes);
            tex.unsent[l.index()] = true;
        }
    }

    tex.waited += real.delta_secs();
    for l in Layer::ALL {
        let i = l.index();
        if !tex.unsent[i] || (l.is_grass() && (view.texel_px >= GRASS_ZOOM || tex.waited < SEND_EVERY_S)) {
            continue;
        }
        if let Some(mut img) = images.get_mut(&tex.images[i]) {
            img.data = Some(tex.cells[i].as_flattened().to_vec());
        }
        tex.unsent[i] = false;
        if l.is_grass() {
            tex.waited = 0.0;
        }
    }
}

/// The background water colour.
pub fn water_colour(settings: &crate::render_cfg::RenderSettings) -> Color {
    let (r, g, b) = settings.colours.water;
    Color::srgb_u8(r, g, b)
}

/// Creates the four empty layer images, and inserts LayerTextures.
pub fn create_layer_textures(ws: WorldSize, images: &mut Assets<Image>) -> LayerTextures {
    let blank = vec![0u8; ws.cells() * 4];
    let handles = [
        images.add(new_image(ws, blank.clone())),
        images.add(new_image(ws, blank.clone())),
        images.add(new_image(ws, blank.clone())),
        images.add(new_image(ws, blank)),
    ];
    LayerTextures {
        images: handles,
        cells: std::array::from_fn(|_| vec![[0; 4]; ws.cells()]),
        unsent: [false; 4],
        waited: SEND_EVERY_S,
        version: u64::MAX,
        lower_dim: f32::NAN,
    }
}
