//! Static layers: four RGBA textures painted from the MapStatic entities (rocks, algae, weed bases...).
//! paint_statics is pure; repaint_statics runs when maps' StaticBase version or lower_dim changes.

use bevy::asset::RenderAssetUsages;
use bevy::image::{Image, ImageSampler};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use ln_core::{Layer, Render, Rgba8, Transform2};
use maps::{grid::footprint, BlobShape, MapStatic, StaticBase, WorldSize};

use crate::app::GameSettings;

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

/// Clears nothing: the caller clears. Paints every static's footprint into its layer's buffer; a static with a
/// BlobShape paints only the texels inside its outline. Within a layer, a higher draw order paints last (on top).
pub fn paint_statics<'a>(
    layers: &mut [Buffer; 4],
    items: impl Iterator<Item = (&'a Transform2, &'a Render, Option<&'a BlobShape>)>,
    ws: WorldSize,
    lower_dim: f32,
) {
    let w = ws.w as usize;
    let mut items: Vec<_> = items.collect();
    items.sort_by_key(|(_, r, _)| r.order());
    for (t, r, shape) in items {
        let px = tint(r.color(), t.layer, lower_dim);
        let fp = footprint(t.pos, t.size, ws);
        let buf = &mut layers[t.layer.index()];
        for (x, y) in fp.cells() {
            if maps::blob_depth(shape.copied(), t.pos, t.size, x, y).is_none() {
                continue;
            }
            buf[y as usize * w + x as usize] = px;
        }
    }
}

/// Image handles for the four layers, the StaticBase version and lower_dim they were last painted with.
#[derive(Resource, Clone)]
pub struct LayerTextures {
    pub images: [Handle<Image>; 4],
    pub version: u64,
    pub lower_dim: f32,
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

pub fn flatten(buf: &Buffer) -> Vec<u8> {
    let mut out = Vec::with_capacity(buf.len() * 4);
    for px in buf {
        out.extend_from_slice(px);
    }
    out
}

/// Repaints the four layer textures when the statics or lower_dim changed. Clears the buffers first.
pub fn repaint_statics(
    ws: Res<WorldSize>,
    base: Res<StaticBase>,
    game: Res<GameSettings>,
    mut tex: ResMut<LayerTextures>,
    mut images: ResMut<Assets<Image>>,
    statics: Query<(&Transform2, &Render, Option<&BlobShape>), With<MapStatic>>,
) {
    let dim = game.lower_dim;
    if tex.version == base.version && tex.lower_dim == dim {
        return;
    }
    let n = ws.cells();
    let mut layers: [Buffer; 4] = [vec![[0; 4]; n], vec![[0; 4]; n], vec![[0; 4]; n], vec![[0; 4]; n]];
    paint_statics(&mut layers, statics.iter(), *ws, dim);
    for (i, buf) in layers.iter().enumerate() {
        if let Some(mut img) = images.get_mut(&tex.images[i]) {
            img.data = Some(flatten(buf));
        }
    }
    tex.version = base.version;
    tex.lower_dim = dim;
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
    LayerTextures { images: handles, version: u64::MAX, lower_dim: f32::NAN }
}
