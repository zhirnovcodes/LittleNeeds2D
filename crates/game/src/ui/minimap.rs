//! The corner map: one pixel per step x step cells, painted once a second. The statics come from the layer pictures
//! (laid over each other), the creatures are drawn over them in their own colour.

use bevy::prelude::*;
use ln_core::{footprint_side, Render, Transform2};
use maps::WorldSize;
use stats::Stats;

use crate::render_cfg::RenderSettings;
use crate::statics::{over, Buffer, LayerTextures};

/// Cells per map pixel: 2, or more when the map would get wider or taller than 512 pixels.
pub fn step(ws: WorldSize) -> u32 {
    ws.w.max(ws.h).div_ceil(512).max(2)
}

pub fn size(ws: WorldSize) -> (u32, u32) {
    let s = step(ws);
    (ws.w.div_ceil(s), ws.h.div_ceil(s))
}

/// RGBA, row 0 = the top of the world.
pub fn paint<'a>(
    ws: WorldSize,
    water: (u8, u8, u8),
    layers: &[Buffer; 4],
    creatures: impl Iterator<Item = (&'a Transform2, &'a Render)>,
) -> Vec<u8> {
    let step = step(ws);
    let (w, h) = size(ws);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = (y * step * ws.w + x * step) as usize;
            let mut c = [water.0, water.1, water.2, 255];
            for l in layers.iter().map(|l| l[i]).filter(|l| l[3] > 0) {
                // Plants are thin spots up close; here they count three times, so green areas still read as green.
                c = over([l[0], l[1], l[2], 255], (l[3] as f32 / 255.0 * 3.0).min(1.0), c);
            }
            px.extend_from_slice(&c);
        }
    }
    for (t, r) in creatures {
        let c = r.color();
        let side = (footprint_side(t.size) / step).max(1) as i32;
        let cell = t.pos * 10.0 / step as f32;
        let (x0, y0) = (cell.x as i32 - side / 2, cell.y as i32 - side / 2);
        for y in y0.max(0)..(y0 + side).min(h as i32) {
            for x in x0.max(0)..(x0 + side).min(w as i32) {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[c.r, c.g, c.b, 255]);
            }
        }
    }
    px
}

pub fn send_map(
    real: Res<Time<bevy_time::Real>>,
    mut wait: Local<f32>,
    ws: Res<WorldSize>,
    settings: Res<RenderSettings>,
    tex: Res<LayerTextures>,
    creatures: Query<(&Transform2, &Render), With<Stats>>,
) {
    *wait -= real.delta_secs();
    if *wait > 0.0 {
        return;
    }
    *wait = settings.ui.map_every_s;
    let px = paint(*ws, settings.colours.water, &tex.cells, creatures.iter());
    let (w, h) = size(*ws);
    super::bridge::page::map(w, h, &px);
}
