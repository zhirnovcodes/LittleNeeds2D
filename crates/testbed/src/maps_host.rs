//! Maps tab: its own App (TimePlugin + CorePlugin + MapsPlugin + LodPlugin through MapsPlugin), the
//! testkit world, a host-only drift system, fill timing, the viewport, the pass toggles, and the
//! views and inspector JSON. LOD on/off rebuilds the App (the LOD layout is fixed at Startup).

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_platform::time::Instant;
use bevy_time::TimePlugin;
use lod::{LodSettings, LodState, Viewport};
use ln_core::{
    column_hues, every_ticks, hue_of, value_of, ColorMask, CorePlugin, IVec2, Lod, Layer, LayerGroup, Render, Rgba8,
    TickSet, Transform2, Vec2, GREY_COLUMN,
};
use maps::tiles::{phase_of, tile_of};
use maps::testkit::{drift_system, spawn_random};
use maps::{
    ColorMap, ColourPasses, ComfortMap, GrassHide, MapStatic, MapsMetrics, MapsPlugin, MapsSet,
    NutritionMap, PositionHash, TexRect, WorldSize,
};
use serde_json::{json, Value};

use crate::core_host::range_from;
use crate::{despawn_all, hex_of, log, swatch};

const COMFORT_EVERY: u32 = 15;
const ROLLING: usize = 30;
const DARK: [u8; 4] = [16, 24, 24, 255];
/// Nutrition at which the view is full green.
const NUTRITION_FULL: f32 = 4.0;

/// "hue 512  V 200", or "grey  V 40" for a colour with no hue.
fn hue_text(c: Rgba8) -> String {
    match hue_of(c) {
        Some(h) => format!("hue {h}  V {}", value_of(c)),
        None => format!("grey  V {}", value_of(c)),
    }
}

/// What one bucket covers: "hue 0-219  V 192-255" or "grey  V 0-63".
fn bucket_text(b: u8) -> String {
    let (row, col) = (b / 8, b % 8);
    let (v0, v1) = (row as u32 * 64, row as u32 * 64 + 63);
    if col == GREY_COLUMN {
        format!("grey  V {v0}-{v1}")
    } else {
        let (h0, h1) = column_hues(col);
        format!("hue {h0}-{h1}  V {v0}-{v1}")
    }
}

/// Wall-clock stamps around the hash, colour and comfort passes: 0 hash, 1 colour, 2 comfort.
#[derive(Resource, Default)]
struct Stamps {
    start: [Option<Instant>; 3],
    recent: [VecDeque<f64>; 3],
}

impl Stamps {
    fn mean(&self, k: usize) -> Option<f64> {
        let r = &self.recent[k];
        if r.is_empty() {
            None
        } else {
            Some(r.iter().sum::<f64>() / r.len() as f64)
        }
    }
}

fn begin<const K: usize>(mut s: ResMut<Stamps>) {
    s.start[K] = Some(Instant::now());
}

fn end<const K: usize>(mut s: ResMut<Stamps>) {
    if let Some(t) = s.start[K].take() {
        let q = &mut s.recent[K];
        if q.len() == ROLLING {
            q.pop_front();
        }
        q.push_back(t.elapsed().as_secs_f64() * 1000.0);
    }
}

/// Builds the App: the maps plugin with LOD on or off, the timing and drift systems.
fn build_app(seed: u64, lod_on: bool) -> (App, LodSettings) {
    let ws = WorldSize::V0;
    let due = every_ticks(COMFORT_EVERY as u64, 0);
    // The tab shows every level over the whole map: a screen of 1024 x 256 px at zoom 8 gives a level-3 window of
    // 256 x 160 cells (+ 2 chunks) = the whole 256 x 160 map, so shift is 0 and levels 3..0 all cover every cell.
    let _ = lod_on;
    let settings = LodSettings {
        enabled: true,
        zoom_min: 8.0,
        zoom_max: 8.0,
        screen_px: bevy_math::UVec2::new(1024, 256),
        ..LodSettings::default()
    };
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: COMFORT_EVERY,
            comfort_offset: 0,
            lod: settings.clone(),
            ..MapsPlugin::default()
        })
        .init_resource::<Stamps>()
        .add_systems(
            FixedUpdate,
            (
                drift_system.in_set(TickSet::Physics).after(MapsSet::Hash),
                begin::<0>.before(MapsSet::Hash),
                end::<0>.after(MapsSet::Hash),
                begin::<1>.after(TickSet::Physics).before(MapsSet::Color),
                end::<1>.after(MapsSet::Color),
                begin::<2>.after(MapsSet::Color).before(MapsSet::Comfort).run_if(due.clone()),
                end::<2>.after(MapsSet::Comfort).run_if(due),
            ),
        );
    // The host owns the viewport; the default centre is the middle of the world, at the middle zoom.
    let zoom = settings.zoom_max;
    app.insert_resource(Viewport {
        centre: Vec2::new(ws.w as f32 / 20.0, ws.h as f32 / 20.0),
        size_m: Vec2::new(settings.screen_px.x as f32 / zoom / 10.0, settings.screen_px.y as f32 / zoom / 10.0),
        zoom,
    });
    (app, settings)
}

pub struct MapsHost {
    pub app: App,
    n: u32,
    seed: u64,
    settings: LodSettings,
    /// Range editor mask for the range views and the inspector. Empty when the range is invalid.
    range: ColorMask,
    pub resumed: bool,
}

impl MapsHost {
    pub fn new(n: u32, seed: u64, lod_on: bool) -> Self {
        let (app, settings) = build_app(seed, lod_on);
        let mut host = MapsHost { app, n, seed, settings, range: ColorMask::EMPTY, resumed: true };
        host.respawn(n, seed);
        host
    }

    /// Rebuilds the App with LOD on or off (the windows and textures are laid out at Startup), then respawns.
    pub fn set_lod(&mut self, on: bool) {
        let range = self.range;
        let (n, seed) = (self.n, self.seed);
        *self = MapsHost::new(n, seed, on);
        self.range = range;
        log::push("info", format!("maps: LOD {}", if on { "on" } else { "off" }));
    }

    pub fn info(&self) -> Value {
        json!({
            "zoom_min": self.settings.zoom_min,
            "zoom_max": self.settings.zoom_max,
            "screen": [self.settings.screen_px.x, self.settings.screen_px.y],
            "lod": self.settings.enabled,
        })
    }

    pub fn respawn(&mut self, n: u32, seed: u64) {
        self.n = n;
        self.seed = seed;
        let world = self.app.world_mut();
        despawn_all(world);
        spawn_random(world, WorldSize::V0, n, seed);
        // The testkit spawns no food: every 5th moving entity on Ground or Crowd becomes Edible (0.5..=4.5), so the
        // nutrition view has something to show.
        let mut q = world.query_filtered::<(Entity, &Transform2), Without<MapStatic>>();
        let food: Vec<(Entity, f32)> = q
            .iter(world)
            .filter(|(_, t)| t.layer.is_collision())
            .enumerate()
            .filter(|(i, _)| i % 5 == 0)
            .map(|(i, (e, _))| (e, 0.5 + (i % 9) as f32 * 0.5))
            .collect();
        for (e, nutrition) in food {
            world.entity_mut(e).insert(maps::Edible { nutrition });
        }
        log::push("info", format!("maps: spawned {n} entities, seed {seed}"));
    }

    /// Moves the viewport to a centre in cells and sets its zoom, clamped to the settings' zoom range.
    pub fn set_viewport(&mut self, cx: f32, cy: f32, zoom: f32) {
        let z = zoom.clamp(self.settings.zoom_min, self.settings.zoom_max);
        let (sx, sy) = (self.settings.screen_px.x as f32, self.settings.screen_px.y as f32);
        let mut vp = self.app.world_mut().resource_mut::<Viewport>();
        vp.centre = Vec2::new(cx / 10.0, cy / 10.0);
        vp.zoom = z;
        vp.size_m = Vec2::new(sx / z / 10.0, sy / z / 10.0);
    }

    pub fn set_grass_hide(&mut self, hide: f32) {
        self.app.world_mut().resource_mut::<GrassHide>().0 = hide.clamp(0.0, 1.0);
    }

    pub fn set_passes(&mut self, grass: bool, rock: bool) {
        *self.app.world_mut().resource_mut::<ColourPasses>() = ColourPasses { grass, rock };
    }

    pub fn set_range(&mut self, hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) {
        self.range = match range_from(hmin, hmax, vmin, vmax, hue, grey) {
            Ok(r) => r.to_mask(),
            Err(_) => ColorMask::EMPTY,
        };
    }

    pub fn update(&mut self) {
        self.app.update();
        self.resumed = false;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Hash, colour and comfort ms, entities, statics, oversize and bake counters, and the v0 counters
    /// added by LOD: bytes per map per level, raster chunks, static overflow, grass texels.
    pub fn metrics(&mut self) -> Value {
        let statics = self.app.world_mut().query::<&MapStatic>().iter(self.app.world()).count();
        let w = self.app.world();
        let s = w.resource::<Stamps>();
        let m = w.resource::<MapsMetrics>();
        let b = &m.bytes;
        let st = w.resource::<LodState>();
        let windows: Vec<Value> = Lod::ALL
            .iter()
            .map(|&l| {
                let r = st.window_rect(l);
                json!({
                    "level": l.0,
                    "active": st.levels[l.0 as usize].active,
                    "rect": [r.x0, r.y0, r.x1, r.y1],
                })
            })
            .collect();
        json!({
            "hash_ms": s.mean(0),
            "color_ms": s.mean(1),
            "comfort_ms": s.mean(2),
            "oversize_color": m.oversize_color,
            "oversize_comfort": m.oversize_comfort,
            "oversize_nutrition": m.oversize_nutrition,
            "statics": statics,
            "bakes": m.bakes,
            "raster_chunks": m.raster_chunks,
            "static_overflow": m.static_overflow,
            "grass_texels": m.grass_texels,
            "rock_cells": m.rock_cells,
            "lod": self.settings.enabled,
            "shift": st.shift,
            "windows": windows,
            "bytes": {
                "colour": b.colour,
                "rock_bits": m.rock_bytes,
                "comfort": b.comfort,
                "comfort_base": b.comfort_base,
                "nutrition": b.nutrition,
                "density": b.density,
                "push_out": b.push_out,
            },
        })
    }

    /// The picture of the entities themselves: each one a square of its own colour over its
    /// footprint, layers drawn bottom to top (Ground, LowerGrass, Crowd, HigherGrass). `only` draws
    /// one layer.
    fn draw_entities(&mut self, only: Option<Layer>) -> Vec<[u8; 4]> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic = vec![DARK; (ws.w * ws.h) as usize];
        let world = self.app.world_mut();
        let mut q = world.query::<(&Transform2, &Render)>();
        for layer in Layer::ALL {
            if only.is_some_and(|o| o != layer) {
                continue;
            }
            for (t, r) in q.iter(world) {
                if t.layer != layer {
                    continue;
                }
                let c = r.color();
                let px = [c.r, c.g, c.b, 255];
                let fp = maps::footprint(t.pos, t.size, ws);
                for y in fp.y0..fp.y1 {
                    let row = (y as u32 * ws.w) as usize;
                    pic[row + fp.x0 as usize..row + fp.x1 as usize].fill(px);
                }
            }
        }
        pic
    }

    /// RGBA bytes, one pixel per cell of the world (256 x 160), row-major. Every pixel shows the texel of
    /// `level` (0..=3) that holds the cell, so lower levels look blockier.
    ///
    /// Views: colour (what entities see: the presence-weighted mix of bucket colours, dimmed by total presence),
    /// hash (entities per texel, black 0 .. white the most in the picture), comfort (-1 red, 0 white, +1 green),
    /// nutrition (black 0 .. green the most in the picture), rocks (white = rock in the texel).
    /// `groups`: 0 Lower, 1 Higher, 2 Both.
    pub fn view(&mut self, view: &str, groups: u32, level: u32) -> Vec<u8> {
        let lod = Lod::ALL[level.min(3) as usize];
        let gs: &[usize] = match groups {
            0 => &[0],
            1 => &[1],
            _ => &[0, 1],
        };
        let w = self.app.world();
        let cm = w.resource::<ColorMap>();
        let hash = w.resource::<PositionHash>();
        let comfort = w.resource::<ComfortMap>();
        let nutrition = w.resource::<NutritionMap>();
        let rocks = w.resource::<maps::RockBits>();
        let st = w.resource::<LodState>();
        let ws = *w.resource::<WorldSize>();
        const GROUP: [LayerGroup; 2] = [LayerGroup::Lower, LayerGroup::Higher];

        // One value per pixel first (for the views normalised by their maximum), then the colours.
        let n = (ws.w * ws.h) as usize;
        let mut out = Vec::with_capacity(n * 4);
        let mut scratch: Vec<u32> = Vec::new();
        let mut vals = vec![0.0f32; n];
        for y in 0..ws.h {
            for x in 0..ws.w {
                let i = (y * ws.w + x) as usize;
                let cell = IVec2::new(x as i32, y as i32);
                let t = lod.texel_of(cell);
                match view {
                    "colour" => {
                        let mut sum = [0u32; 3];
                        let mut total = 0u32;
                        for &g in gs {
                            if let Some(p) = cm.layers[g].get(st, lod, cell) {
                                for b in 0..32u8 {
                                    let k = p.get(b) as u32;
                                    if k > 0 {
                                        let (r, gg, bl) = swatch(b);
                                        sum[0] += r as u32 * k;
                                        sum[1] += gg as u32 * k;
                                        sum[2] += bl as u32 * k;
                                        total += k;
                                    }
                                }
                            }
                        }
                        let px = if total == 0 {
                            [0, 0, 0, 255]
                        } else {
                            let bright = total.min(15) as f32 / 15.0;
                            let c = |s: u32| ((s as f32 / total as f32) * bright) as u8;
                            [c(sum[0]), c(sum[1]), c(sum[2]), 255]
                        };
                        out.extend_from_slice(&px);
                    }
                    "hash" => {
                        let mut count = 0usize;
                        for &g in gs {
                            scratch.clear();
                            hash.layers[g].in_texel(lod, t, &mut scratch);
                            count += scratch.len();
                        }
                        vals[i] = count as f32;
                    }
                    "comfort" => {
                        let mut sum = 0.0f32;
                        for &g in gs {
                            sum += comfort.layers[g].get(st, lod, cell).unwrap_or(0.0);
                        }
                        let v = (sum / gs.len() as f32).clamp(-1.0, 1.0);
                        // -1 red, 0 white, +1 green.
                        let k = ((1.0 - v.abs()) * 255.0) as u8;
                        out.extend_from_slice(&if v < 0.0 { [255, k, k, 255] } else { [k, 255, k, 255] });
                    }
                    "nutrition" => {
                        vals[i] = gs.iter().map(|&g| nutrition.layers[g].get(st, lod, cell).unwrap_or(0.0)).sum();
                    }
                    _ => {
                        let rock = gs.iter().any(|&g| rocks.count(GROUP[g], lod, t) > 0);
                        out.extend_from_slice(&if rock { [255, 255, 255, 255] } else { [0, 0, 0, 255] });
                    }
                }
            }
        }
        if view == "hash" || view == "nutrition" {
            let max = vals.iter().copied().fold(0.0f32, f32::max);
            for v in vals {
                let k = if max > 0.0 { (v / max * 255.0) as u8 } else { 0 };
                out.extend_from_slice(&if view == "hash" { [k, k, k, 255] } else { [0, k, 0, 255] });
            }
        }
        out
    }

    /// Everything the inspector shows about one cell: the tile and phase, and per level (0..=3) the
    /// presence nibbles of both groups, comfort, nutrition and rock presence at that level's texel;
    /// then the entities whose footprint covers the cell in the chosen level's hash.
    pub fn inspect(&self, x: u32, y: u32, level: u32) -> Value {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        if x >= ws.w || y >= ws.h {
            return json!({ "error": "outside the world" });
        }
        let cm = w.resource::<ColorMap>();
        let hash = w.resource::<PositionHash>();
        let comfort = w.resource::<ComfortMap>();
        let nutrition = w.resource::<NutritionMap>();
        let rocks = w.resource::<maps::RockBits>();
        let rock_colour = w.resource::<maps::RockColour>();
        let st = w.resource::<LodState>();
        let cell = IVec2::new(x as i32, y as i32);
        let lod = Lod::ALL[level.min(3) as usize];

        let (tx, ty) = tile_of(cell);
        let phase = phase_of(maps::TileId((ty * ws.tiles_x() + tx) as u32), ws);

        let levels: Vec<Value> = Lod::ALL
            .iter()
            .map(|&l| {
                let has = st.has(l, cell);
                let texel = l.texel_of(cell);
                let groups: Vec<Value> = [("Lower", 0usize), ("Higher", 1usize)]
                    .iter()
                    .map(|&(name, g)| {
                        let p = cm.layers[g].get(st, l, cell);
                        let bits: Vec<Value> = match &p {
                            None => Vec::new(),
                            Some(p) => (0..32u8)
                                .filter(|&b| p.get(b) > 0)
                                .map(|b| {
                                    let (r, gg, bl) = swatch(b);
                                    json!({ "b": b, "hex": hex_of(r, gg, bl), "n": p.get(b), "bucket": bucket_text(b) })
                                })
                                .collect(),
                        };
                        json!({
                            "group": name,
                            "present": p.is_some(),
                            "mask": p.as_ref().map_or(0, |p| p.mask().0),
                            "buckets": bits,
                            "in_range": p.as_ref().map_or(0, |p| p.in_range(self.range)),
                            "rock": ({
                                let gr = if g == 0 { LayerGroup::Lower } else { LayerGroup::Higher };
                                let n = rocks.count(gr, l, texel);
                                let cpt = l.cells_per_texel() as f32;
                                let c = Vec2::new(texel.x as f32 * cpt + cpt * 0.5, texel.y as f32 * cpt + cpt * 0.5);
                                if n > 0 {
                                    json!({ "cells": n, "keep": 1.0 - n as f32 / (cpt * cpt), "bucket": maps::rock_bucket(rock_colour, c) })
                                } else {
                                    Value::Null
                                }
                            }),
                        })
                    })
                    .collect();
                let comfort_v: Vec<Value> = [("Ground", 0usize), ("Crowd", 1usize)]
                    .iter()
                    .map(|&(name, i)| json!({ "layer": name, "value": comfort.layers[i].get(st, l, cell) }))
                    .collect();
                let nut_v: Vec<Value> = [("Ground", 0usize), ("Crowd", 1usize)]
                    .iter()
                    .map(|&(name, i)| json!({ "layer": name, "value": nutrition.layers[i].get(st, l, cell) }))
                    .collect();
                json!({
                    "level": l.0,
                    "has": has,
                    "texel": [texel.x, texel.y],
                    "groups": groups,
                    "comfort": comfort_v,
                    "nutrition": nut_v,
                })
            })
            .collect();

        // Entities whose footprint covers this cell, from the hash of each collision layer at the chosen level.
        let mut found: Vec<u32> = Vec::new();
        let mut entities: Vec<Value> = Vec::new();
        for h in hash.layers.iter() {
            found.clear();
            h.in_texel(lod, lod.texel_of(cell), &mut found);
            for &i in &found {
                let e = h.entry(i).entity;
                let rect = TexRect { x0: x as i32, y0: y as i32, x1: x as i32 + 1, y1: y as i32 + 1 };
                let fp = h.entry(i).fp;
                if !fp.intersects(rect) {
                    continue;
                }
                let t = w.get::<Transform2>(e);
                let r = w.get::<Render>(e);
                if let (Some(t), Some(r)) = (t, r) {
                    entities.push(json!({
                        "entity": format!("{e:?}"),
                        "layer": format!("{:?}", t.layer),
                        "size": t.size,
                        "colour": hex_of(r.color().r, r.color().g, r.color().b),
                        "hue": hue_text(r.color()),
                    }));
                }
            }
        }

        json!({
            "error": null,
            "x": x,
            "y": y,
            "level": lod.0,
            "tile": [tx, ty],
            "phase": phase,
            "levels": levels,
            "entities": entities,
        })
    }
}


