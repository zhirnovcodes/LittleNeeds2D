//! One picture sheet for every sprite: the creature pictures at 3 sizes, the poop shapes and a white block, in one image,
//! so Bevy draws all the sprites in one batch (it batches only neighbours with the same image). A sprite picks its picture
//! with `Sprite.rect`. Neighbours are 1 px apart (see-through), and the sampling is nearest, so they never bleed.

use std::collections::HashMap;

use bevy::prelude::*;
use ln_core::Lod;
use maps::WorldSize;

use crate::shapes::{pick, poop_mask, PX};
use crate::statics::new_image;

/// Empty px around every picture.
pub const BORDER: u32 = 1;
/// Sheet width. WebGL2 guarantees 4096; the sheet is far smaller.
pub const SHEET_W: u32 = 512;
/// Side of the white block (opaque), for sprites that show no picture.
pub const WHITE_SIDE: u32 = 4;
/// Poop shapes (pick() gives a number below this).
pub const POOP_COUNT: usize = 64;

/// A picture to pack: RGBA bytes, row 0 on top.
pub struct Pic {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// The packed sheet: its size, its RGBA bytes and the texel rect of each picture (same order as the input).
pub struct Packed {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub rects: Vec<URect>,
}

/// Packs the pictures in rows (shelves), tallest first, each with a BORDER px empty frame. Panics if one is wider than the sheet.
pub fn pack(pics: &[Pic], width: u32) -> Packed {
    let mut order: Vec<usize> = (0..pics.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(pics[i].h));
    let mut rects = vec![URect::default(); pics.len()];
    let (mut x, mut y, mut row_h) = (0u32, 0u32, 0u32);
    for &i in &order {
        let (cw, ch) = (pics[i].w + 2 * BORDER, pics[i].h + 2 * BORDER);
        assert!(cw <= width, "picture wider than the sheet");
        if x + cw > width {
            (x, y, row_h) = (0, y + row_h, 0);
        }
        rects[i] = URect::new(x + BORDER, y + BORDER, x + BORDER + pics[i].w, y + BORDER + pics[i].h);
        x += cw;
        row_h = row_h.max(ch);
    }
    let h = (y + row_h).max(1);
    let mut rgba = vec![0u8; (width * h * 4) as usize];
    for (p, r) in pics.iter().zip(&rects) {
        for row in 0..p.h {
            let dst = (((r.min.y + row) * width + r.min.x) * 4) as usize;
            let src = (row * p.w * 4) as usize;
            rgba[dst..dst + (p.w * 4) as usize].copy_from_slice(&p.rgba[src..src + (p.w * 4) as usize]);
        }
    }
    Packed { w: width, h, rgba, rects }
}

fn rect_of(r: URect) -> Rect {
    Rect::new(r.min.x as f32, r.min.y as f32, r.max.x as f32, r.max.y as f32)
}

/// The sheet image and where each picture is in it.
#[derive(Resource)]
pub struct SpriteAtlas {
    pub image: Handle<Image>,
    /// Per creature type: the big (32), small (16) and tiny (4 in an 8 frame) picture.
    looks: HashMap<String, [Rect; 3]>,
    poop: Vec<Rect>,
    white: Rect,
    pub size: UVec2,
}

impl SpriteAtlas {
    /// The pictures of every creature type, the poop shapes and the white block, packed. Returns the sheet and the keys:
    /// type names (3 pictures each, in the order of `names`), then the poops, then the white block.
    pub fn build_pics(names: &[String]) -> (Vec<Pic>, Vec<Option<usize>>) {
        let mut pics = Vec::new();
        let mut have = Vec::new();
        for name in names {
            let all: Option<Vec<Pic>> = [Lod(2), Lod(1), Lod(0)]
                .iter()
                .map(|&l| creatures::at_lod(name, 0, l).map(|s| Pic { w: s.side, h: s.side, rgba: s.px.concat() }))
                .collect();
            match all {
                Some(v) => {
                    have.push(Some(pics.len()));
                    pics.extend(v);
                }
                None => have.push(None),
            }
        }
        for seed in 0..POOP_COUNT as u64 {
            let m = poop_mask(seed);
            let mut rgba = Vec::with_capacity(PX * PX * 4);
            for row in m.iter() {
                for &on in row {
                    // White, so the sprite's colour tints it; the empty part is see-through white.
                    rgba.extend_from_slice(&[255, 255, 255, if on { 255 } else { 0 }]);
                }
            }
            pics.push(Pic { w: PX as u32, h: PX as u32, rgba });
        }
        let n = (WHITE_SIDE * WHITE_SIDE * 4) as usize;
        pics.push(Pic { w: WHITE_SIDE, h: WHITE_SIDE, rgba: vec![255; n] });
        (pics, have)
    }

    pub fn new(images: &mut Assets<Image>) -> Self {
        let names: Vec<String> = creatures::load_types().map(|t| t.into_iter().map(|c| c.name).collect()).unwrap_or_default();
        let (pics, have) = Self::build_pics(&names);
        let packed = pack(&pics, SHEET_W);
        let r = |i: usize| rect_of(packed.rects[i]);
        let looks = names
            .iter()
            .zip(&have)
            .filter_map(|(n, at)| at.map(|i| (n.clone(), [r(i), r(i + 1), r(i + 2)])))
            .collect();
        let poop_at = have.iter().flatten().count() * 3;
        let poop = (0..POOP_COUNT).map(|i| r(poop_at + i)).collect();
        let white = r(pics.len() - 1);
        let size = UVec2::new(packed.w, packed.h);
        let image = images.add(new_image(WorldSize { w: packed.w, h: packed.h }, packed.rgba));
        Self { image, looks, poop, white, size }
    }

    /// The 3 pictures of a creature type, if it has them.
    pub fn look(&self, name: &str) -> Option<[Rect; 3]> {
        self.looks.get(name).copied()
    }

    /// Makes the sprite show the white block (tinted by its colour).
    pub fn plain(&self, sprite: &mut Sprite) {
        sprite.image = self.image.clone();
        sprite.rect = Some(self.white);
    }

    /// Gives a poop's sprite its shape. Returns its rotation.
    pub fn poop(&self, sprite: &mut Sprite, e: Entity) -> Quat {
        let (i, turn) = pick(e);
        sprite.image = self.image.clone();
        sprite.rect = Some(self.poop[i % POOP_COUNT]);
        sprite.flip_x = turn & 1 != 0;
        sprite.flip_y = turn & 2 != 0;
        Quat::from_rotation_z(if turn & 4 != 0 { std::f32::consts::FRAC_PI_2 } else { 0.0 })
    }
}

impl FromWorld for SpriteAtlas {
    fn from_world(world: &mut World) -> Self {
        Self::new(&mut world.resource_mut::<Assets<Image>>())
    }
}
