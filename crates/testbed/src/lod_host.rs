//! LOD tab: a plain demonstration of the four texture definitions. Its own App (TimePlugin,
//! CorePlugin, LodPlugin) on a fixed 4096-cell world. Drifting dots OR their colour bucket into one
//! LodTex<ColorMask> over their footprint at the cell's hi level; the texture then downsamples
//! hi -> lo. Everything is cleared and refilled every tick.

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_math::UVec2;
use bevy_time::TimePlugin;
use lod::{LodPlugin, LodSettings, LodState, LodTex, Reduce, Viewport};
use ln_core::{to_texel, ColorMask, CorePlugin, IVec2, Layer, Lod, SimRng, SimTick, TexRect, TickSet, Transform2, Vec2, WorldSize, DT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{despawn_all, hex_of, log, swatch};

/// World side in cells (fixed).
pub const WORLD: u32 = 4096;
/// Colour of an empty texel.
const DARK: [u8; 3] = [16, 24, 24];
/// Outside the level's texture.
const OUTSIDE: [u8; 3] = [6, 8, 8];
/// Hue view resolution (pixels per side).
pub const HUE_PX: u32 = 512;

/// Settings the page can change. Apply sends them as JSON.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LodConfig {
    pub enabled: bool,
    /// Px per cell at the game's furthest zoom.
    pub zoom_min: f32,
    /// Px per cell at the game's closest zoom. Level 3 is sized for the screen at this zoom.
    pub zoom_max: f32,
    pub screen: [u32; 2],
    /// Window step and alignment, in cells.
    pub chunk: u32,
}

impl Default for LodConfig {
    /// LOD on, zoom 4..8 px per cell, a 1920 x 1080 screen, 64-cell chunks: level 3 is 384 x 320 cells.
    fn default() -> Self {
        let defaults = LodSettings::default();
        Self {
            enabled: true,
            zoom_min: defaults.zoom_min,
            zoom_max: defaults.zoom_max,
            screen: [defaults.screen_px.x, defaults.screen_px.y],
            chunk: defaults.chunk,
        }
    }
}

impl LodConfig {
    fn settings(&self) -> LodSettings {
        LodSettings {
            enabled: self.enabled,
            zoom_min: self.zoom_min,
            zoom_max: self.zoom_max,
            screen_px: UVec2::new(self.screen[0], self.screen[1]),
            chunk: self.chunk,
            min_shift: 0,
            shift_settle_s: 0.0,
        }
    }
}

/// One dot: its colour bucket and drift in metres per second.
#[derive(Component, Clone, Copy)]
struct Demo {
    bucket: u8,
    drift: Vec2,
}

#[derive(Resource)]
struct Colour(LodTex<ColorMask>);

fn drift_system(mut q: Query<(&mut Transform2, &mut Demo)>) {
    let max = WORLD as f32 / 10.0 - 0.01;
    for (mut t, mut d) in &mut q {
        t.pos += d.drift * DT;
        if t.pos.x < 0.0 || t.pos.x > max {
            d.drift.x = -d.drift.x;
            t.pos.x = t.pos.x.clamp(0.0, max);
        }
        if t.pos.y < 0.0 || t.pos.y > max {
            d.drift.y = -d.drift.y;
            t.pos.y = t.pos.y.clamp(0.0, max);
        }
    }
}

/// Clears every level, ORs each dot's bucket over its footprint at its centre cell's finest level,
/// then downsamples with Or down the chain to level 0.
fn fill_system(st: Res<LodState>, mut colour: ResMut<Colour>, q: Query<(&Transform2, &Demo)>) {
    if colour.0.ensure(&st) {
        log::push("info", format!("lod: textures reallocated (generation {})", st.generation));
    }
    for k in Lod::ALL {
        colour.0.clear_level(k);
    }
    for (t, d) in &q {
        let hi = st.hi_at(to_texel(t.pos));
        let half = (t.size / 2.0).max(0.5);
        let c = t.pos * 10.0;
        let rect = TexRect {
            x0: (c.x - half).floor() as i32,
            y0: (c.y - half).floor() as i32,
            x1: (c.x + half).ceil() as i32,
            y1: (c.y + half).ceil() as i32,
        };
        let bit = ColorMask::from_bucket(d.bucket);
        colour.0.for_each_texel(&st, hi, rect, |_, m| *m |= bit);
    }
    colour.0.downsample(&st, Reduce::Or);
}

/// The viewport in cells: centre +- screen_px / zoom / 2.
fn view_rect(vp: &Viewport, s: &LodSettings) -> TexRect {
    let size = s.screen_px.as_vec2() / vp.zoom.max(1e-6);
    let c = vp.centre * 10.0;
    let half = size / 2.0;
    TexRect {
        x0: (c.x - half.x).floor() as i32,
        y0: (c.y - half.y).floor() as i32,
        x1: (c.x + half.x).ceil() as i32,
        y1: (c.y + half.y).ceil() as i32,
    }
}

/// Average colour of the buckets in a mask. None for an empty mask.
fn mask_rgb(mask: u32) -> Option<[u8; 3]> {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for bit in 0..32u8 {
        if mask & (1 << bit) != 0 {
            let (sr, sg, sb) = swatch(bit);
            r += sr as u32;
            g += sg as u32;
            b += sb as u32;
            n += 1;
        }
    }
    (n > 0).then(|| [(r / n) as u8, (g / n) as u8, (b / n) as u8])
}

/// The area where level k is present (every cell there has level k and all coarser ones): level 0 is
/// the world; level k > 0 is the rect of the zone whose finest level is k at this shift (zone 3 - k - shift),
/// or None when no zone reaches it.
fn hi_rect(st: &LodState, k: Lod) -> Option<TexRect> {
    if !st.enabled {
        return (k == Lod::L3).then_some(TexRect { x0: 0, y0: 0, x1: WORLD as i32, y1: WORLD as i32 });
    }
    if k == Lod::L0 {
        return Some(TexRect { x0: 0, y0: 0, x1: WORLD as i32, y1: WORLD as i32 });
    }
    let z = 3 - k.0 as i32 - st.shift as i32;
    (0..3).contains(&z).then(|| st.zone_rects[z as usize])
}

/// Where the level's texture lands on the hue view: the texture's cells fitted into HUE_PX square,
/// aspect kept, centred. Returns (texture rect in cells, cells per pixel, pixel offset).
fn hue_fit(st: &LodState, k: Lod) -> (TexRect, f32, Vec2) {
    let r = st.level_rect(k);
    let w = r.w().max(1) as f32;
    let h = r.h().max(1) as f32;
    let cpp = (w / HUE_PX as f32).max(h / HUE_PX as f32);
    let off = Vec2::new((HUE_PX as f32 - w / cpp) / 2.0, (HUE_PX as f32 - h / cpp) / 2.0);
    (r, cpp, off)
}

pub struct LodHost {
    pub app: App,
    pub n: u32,
    pub seed: u64,
    /// Set when the tab was switched back to; the first frame's time is not counted.
    pub resumed: bool,
    config: LodConfig,
}

impl LodHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let config = LodConfig::default();
        let ws = WorldSize { w: WORLD, h: WORLD };
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .insert_resource(ws)
            .add_plugins(LodPlugin { settings: config.settings() })
            .add_systems(FixedUpdate, (drift_system, fill_system).chain().in_set(TickSet::Physics));
        let vp = Viewport { centre: Vec2::splat(WORLD as f32 / 20.0), size_m: Vec2::ZERO, zoom: 8.0 };
        let state = LodState::build(&config.settings(), ws, &vp);
        app.insert_resource(Colour(LodTex::new(&state, ColorMask::EMPTY)));
        app.insert_resource(vp);
        let mut host = LodHost { app, n, seed, resumed: true, config };
        host.respawn(n, seed);
        host
    }

    /// Despawns the dots and spawns n new ones.
    pub fn respawn(&mut self, n: u32, seed: u64) {
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        let mut rng = SimRng::from_seed(seed ^ 0x10D);
        let side_m = WORLD as f32 / 10.0;
        for _ in 0..n {
            let pos = Vec2::new(rng.range_f32(0.0, side_m), rng.range_f32(0.0, side_m));
            let size = rng.range_f32(8.0, 32.0);
            let bucket = rng.range_u32(0, 32) as u8;
            let drift = Vec2::new(rng.range_f32(-3.0, 3.0), rng.range_f32(-3.0, 3.0));
            world.spawn((Transform2::new(pos, size, Layer::Ground), Demo { bucket, drift }));
        }
        log::push("info", format!("lod: {n} dots, seed {seed}"));
    }

    /// Viewport centre in cells and zoom, from the page.
    pub fn set_viewport(&mut self, cx: f32, cy: f32, zoom: f32) {
        let s = self.app.world().resource::<LodSettings>().clone();
        let size = s.screen_px.as_vec2() / zoom.max(1e-6);
        self.app.insert_resource(Viewport {
            centre: Vec2::new(cx, cy) / 10.0,
            size_m: size / 10.0,
            zoom,
        });
    }

    /// Applies settings; the textures reallocate on the next tick.
    pub fn apply(&mut self, cfg: LodConfig) -> Result<(), String> {
        if !(cfg.zoom_min.is_finite() && cfg.zoom_max.is_finite() && cfg.zoom_min > 0.0) {
            return Err("zoom min must be above 0 and zoom max finite".into());
        }
        if cfg.zoom_max < cfg.zoom_min {
            return Err("zoom max must be at least zoom min".into());
        }
        if cfg.chunk == 0 || cfg.chunk % 8 != 0 {
            return Err("chunk must be a multiple of 8".into());
        }
        self.app.insert_resource(cfg.settings());
        log::push("info", format!("lod: settings applied (enabled {})", cfg.enabled));
        self.config = cfg;
        Ok(())
    }

    pub fn config_json(&self) -> Value {
        serde_json::to_value(&self.config).unwrap_or(Value::Null)
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    fn state(&self) -> &LodState {
        self.app.world().resource::<LodState>()
    }

    /// World view: the area each level is written in (L0..L3), the viewport, the dots.
    pub fn world_json(&mut self) -> Value {
        let st = self.state().clone();
        let vp = *self.app.world().resource::<Viewport>();
        let s = self.app.world().resource::<LodSettings>().clone();
        let view = view_rect(&vp, &s);
        let levels: Vec<Value> = Lod::ALL
            .iter()
            .map(|k| {
                let r = hi_rect(&st, *k).map(|r| [r.x0, r.y0, r.x1, r.y1]);
                json!({ "lod": k.0, "rect": r, "texels": st.texels(*k).to_array() })
            })
            .collect();
        let world = self.app.world_mut();
        let dots: Vec<f32> = world
            .query::<(&Transform2, &Demo)>()
            .iter(world)
            .flat_map(|(t, d)| [t.pos.x * 10.0, t.pos.y * 10.0, t.size, d.bucket as f32])
            .collect();
        json!({
            "world": WORLD,
            "shift": st.shift,
            "viewport": [view.x0, view.y0, view.x1, view.y1],
            "zoom": vp.zoom,
            "levels": levels,
            "dots": dots,
        })
    }

    /// Metrics: per level texture size and bytes, and the total against one full-resolution texture.
    pub fn metrics_json(&self) -> Value {
        let st = self.state();
        let bytes = self.app.world().resource::<Colour>().0.bytes();
        let levels: Vec<Value> = Lod::ALL
            .iter()
            .map(|k| {
                let r = st.level_rect(*k);
                json!({
                    "lod": k.0,
                    "used": st.levels[k.0 as usize].active,
                    "texture_cells": [r.w(), r.h()],
                    "texels": st.texels(*k).to_array(),
                    "bytes": bytes[k.0 as usize],
                })
            })
            .collect();
        let tick = self.app.world().resource::<SimTick>().0;
        json!({
            "tick": tick,
            "shift": st.shift,
            "levels": levels,
            "total_bytes": bytes.iter().sum::<usize>(),
            "full_res_bytes": WORLD as u64 * WORLD as u64 * std::mem::size_of::<ColorMask>() as u64,
            "generation": st.generation,
            "dots": self.n,
        })
    }

    /// One level's texture as RGBA, HUE_PX square: the texture's area fitted in, aspect kept. Each
    /// pixel shows the texel under it (the average colour of its buckets, dark when empty).
    pub fn hue_view(&self, lvl: u32) -> Vec<u8> {
        let st = self.state();
        let colour = &self.app.world().resource::<Colour>().0;
        let k = Lod(lvl.min(3) as u8);
        let n = HUE_PX as i32;
        let mut out = vec![0u8; (n * n * 4) as usize];
        let (r, cpp, off) = hue_fit(st, k);
        let has_tex = st.texels(k).x > 0;
        for py in 0..n {
            for px in 0..n {
                let cell = Vec2::new((px as f32 + 0.5 - off.x) * cpp, (py as f32 + 0.5 - off.y) * cpp);
                let cell = IVec2::new(r.x0 + cell.x.floor() as i32, r.y0 + cell.y.floor() as i32);
                let rgb = if has_tex && r.contains(cell.x, cell.y) {
                    let m = *colour_texel(colour, k, cell);
                    mask_rgb(m.0).unwrap_or(DARK)
                } else {
                    OUTSIDE
                };
                let o = ((py * n + px) * 4) as usize;
                out[o..o + 3].copy_from_slice(&rgb);
                out[o + 3] = 255;
            }
        }
        out
    }

    /// The texel under a hue-view pixel of level lvl: its cell, texel and buckets.
    pub fn inspect(&self, lvl: u32, px: f32, py: f32) -> Value {
        let st = self.state();
        let colour = &self.app.world().resource::<Colour>().0;
        let k = Lod(lvl.min(3) as u8);
        let (r, cpp, off) = hue_fit(st, k);
        let cell = IVec2::new(r.x0 + ((px - off.x) * cpp).floor() as i32, r.y0 + ((py - off.y) * cpp).floor() as i32);
        if st.texels(k).x == 0 || !r.contains(cell.x, cell.y) {
            return json!({ "error": format!("outside level {} texture", k.0) });
        }
        let mask = colour_texel(colour, k, cell).0;
        let buckets: Vec<Value> = (0..32u8)
            .filter(|b| mask & (1 << b) != 0)
            .map(|b| {
                let (r, g, bl) = swatch(b);
                json!({ "b": b, "hex": hex_of(r, g, bl) })
            })
            .collect();
        let zone = ["A", "B", "C", "D"][st.zone_of(cell) as usize];
        json!({ "lod": k.0, "cell": [cell.x, cell.y], "texel": k.texel_of(cell).to_array(), "zone": zone, "buckets": buckets })
    }
}

/// The stored texel of level k at a cell, whatever the cell's levels are (the hue view shows the
/// texture as it is).
fn colour_texel(colour: &LodTex<ColorMask>, k: Lod, cell: IVec2) -> &ColorMask {
    colour.texel_ref(k, k.texel_of(cell))
}

pub fn lod_config_text(text: &str) -> Result<LodConfig, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// The layout of the tabs without a camera (physics, paths, vision, stats), as in the Maps tab: a screen of 1024 x 256 px at the only
/// zoom, 8, gives a level-3 window over the whole 256 x 160 map, so every cell has all 4 levels.
pub fn whole_map() -> (LodSettings, Viewport) {
    let settings = LodSettings {
        enabled: true,
        zoom_min: 8.0,
        zoom_max: 8.0,
        screen_px: bevy_math::UVec2::new(1024, 256),
        ..LodSettings::default()
    };
    (settings, Viewport { centre: Vec2::new(12.8, 8.0), size_m: Vec2::new(25.6, 16.0), zoom: 8.0 })
}
