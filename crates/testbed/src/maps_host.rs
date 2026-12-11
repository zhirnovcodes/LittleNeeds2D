//! Maps tab: its own App (TimePlugin + CorePlugin + MapsPlugin), the testkit world, a host-only
//! drift system, fill timing, and the views and inspector JSON.

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_platform::time::Instant;
use bevy_time::TimePlugin;
use ln_core::{
    column_hues, every_ticks, hue_of, value_of, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Render, Rgba8,
    TickSet, Transform2, GREY_COLUMN,
};
use maps::tiles::{phase_of, tile_of};
use maps::testkit::{drift_system, spawn_random};
use maps::{
    CollisionLayer, ColorMap, ComfortMap, MapStatic, MapsMetrics, MapsPlugin, MapsSet, PositionHash, TexRect,
    WorldSize,
};
use serde_json::{json, Value};

use crate::core_host::range_from;
use crate::{despawn_all, hex_of, log, swatch};

const COMFORT_EVERY: u32 = 15;
const ROLLING: usize = 30;
const DARK: [u8; 4] = [16, 24, 24, 255];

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

pub struct MapsHost {
    pub app: App,
    /// Range editor mask for the range views and the inspector. Empty when the range is invalid.
    range: ColorMask,
    pub resumed: bool,
}

impl MapsHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let ws = WorldSize::V0;
        let due = every_ticks(COMFORT_EVERY as u64, 0);
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .add_plugins(MapsPlugin {
                size: ws,
                comfort_every: COMFORT_EVERY,
                comfort_offset: 0,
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
        let mut host = MapsHost { app, range: ColorMask::EMPTY, resumed: true };
        host.respawn(n, seed);
        host
    }

    pub fn respawn(&mut self, n: u32, seed: u64) {
        let world = self.app.world_mut();
        despawn_all(world);
        spawn_random(world, WorldSize::V0, n, seed);
        log::push("info", format!("maps: spawned {n} entities, seed {seed}"));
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

    /// Hash, colour and comfort ms, entities, oversize counts, statics.
    pub fn metrics(&mut self) -> Value {
        let statics = self.app.world_mut().query::<&MapStatic>().iter(self.app.world()).count();
        let w = self.app.world();
        let s = w.resource::<Stamps>();
        let m = w.resource::<MapsMetrics>();
        json!({
            "hash_ms": s.mean(0),
            "color_ms": s.mean(1),
            "comfort_ms": s.mean(2),
            "oversize_color": m.oversize_color,
            "oversize_comfort": m.oversize_comfort,
            "statics": statics,
        })
    }

    /// The picture of the entities themselves: each one a square of its own colour over its
    /// footprint, layers drawn bottom to top (Ground, LowerGrass, Crowd, HigherGrass). `only` draws
    /// one layer. This replaces the colour map's old display colour: the map holds masks only.
    fn draw_entities(&mut self, only: Option<Layer>) -> Vec<[u8; 4]> {
        let ws = *self.app.world().resource::<WorldSize>();
        let mut pic = vec![DARK; (ws.w * ws.h) as usize];
        let world = self.app.world_mut();
        let mut q = world.query::<(&Transform2, &Render)>();
        for layer in [Layer::Ground, Layer::LowerGrass, Layer::Crowd, Layer::HigherGrass] {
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

    /// RGBA bytes, 256 x 160 texels, row-major.
    pub fn view(&mut self, view: &str, opt: u32) -> Vec<u8> {
        #[derive(PartialEq)]
        enum V { Entities, Layer, Mix, Seen, Range, Hash, Comfort }
        let v = match view {
            "layer" => V::Layer,
            "mix" => V::Mix,
            "seen" => V::Seen,
            "range" => V::Range,
            "hash" => V::Hash,
            "comfort" => V::Comfort,
            _ => V::Entities,
        };
        let layer_opt = Layer::from_index(opt.min(3) as u8).unwrap_or(Layer::Ground);
        // Only views that show the entities pay for drawing them.
        let pic = match v {
            V::Layer => self.draw_entities(Some(layer_opt)),
            V::Entities | V::Seen | V::Range => self.draw_entities(None),
            _ => Vec::new(),
        };
        let w = self.app.world();
        let cm = w.resource::<ColorMap>();
        let hash = w.resource::<PositionHash>();
        let comfort = w.resource::<ComfortMap>();
        let ws = *w.resource::<WorldSize>();
        let dim = |c: [u8; 4]| [(c[0] as f32 * 0.35) as u8, (c[1] as f32 * 0.35) as u8, (c[2] as f32 * 0.35) as u8, 255];
        let mut out = Vec::with_capacity((ws.w * ws.h * 4) as usize);
        for y in 0..ws.h {
            for x in 0..ws.w {
                let i = (y * ws.w + x) as usize;
                let px = match v {
                    V::Entities | V::Layer => pic[i],
                    V::Mix => {
                        // Viewer colour: each bucket in the mask drawn as its swatch (the bucket's centre
                        // hue and brightness, turned into RGB here, lazily, for the picture only).
                        // Several buckets on one texel are averaged in the picture; creatures read the bits.
                        let m = match opt {
                            0..=3 => cm.layer(layer_opt).mask.get(x, y),
                            4 => cm.seen_mask(LayerGroup::Lower, x, y),
                            _ => cm.seen_mask(LayerGroup::Higher, x, y),
                        };
                        if m.is_empty() {
                            DARK
                        } else {
                            let (mut sum, n) = ([0u32; 3], m.count());
                            for b in m.iter() {
                                let (r, g, bl) = swatch(b);
                                sum[0] += r as u32;
                                sum[1] += g as u32;
                                sum[2] += bl as u32;
                            }
                            [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255]
                        }
                    }
                    V::Seen => {
                        let g = if opt == 0 { LayerGroup::Lower } else { LayerGroup::Higher };
                        if cm.seen_mask(g, x, y).is_empty() { dim(pic[i]) } else { pic[i] }
                    }
                    V::Range => {
                        let hit = match opt {
                            0..=3 => cm.cell_has(layer_opt, x, y, self.range),
                            4 => cm.seen_cell_has(LayerGroup::Lower, x, y, self.range),
                            _ => cm.seen_cell_has(LayerGroup::Higher, x, y, self.range),
                        };
                        if hit { [255, 255, 255, 255] } else { dim(pic[i]) }
                    }
                    V::Hash => {
                        let n = hash.layers[(opt & 1) as usize].cell(x, y).len();
                        if n == 0 {
                            [0, 0, 0, 255]
                        } else {
                            // 1 entity blue, 4 or more yellow.
                            let t = ((n as f32 - 1.0) / 3.0).clamp(0.0, 1.0);
                            [(255.0 * t) as u8, (255.0 * t) as u8, (255.0 * (1.0 - t)) as u8, 255]
                        }
                    }
                    V::Comfort => {
                        let cl = if opt & 1 == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
                        let v = comfort.read(cl, x, y);
                        // -1 red, 0 white, +1 green.
                        let k = (1.0 - v.abs()).clamp(0.0, 1.0);
                        if v < 0.0 {
                            [255, (255.0 * k) as u8, (255.0 * k) as u8, 255]
                        } else {
                            [(255.0 * k) as u8, 255, (255.0 * k) as u8, 255]
                        }
                    }
                };
                out.extend_from_slice(&px);
            }
        }
        out
    }

    /// Everything the inspector shows about one texel.
    pub fn inspect(&self, x: u32, y: u32) -> Value {
        let w = self.app.world();
        let ws = *w.resource::<WorldSize>();
        if x >= ws.w || y >= ws.h {
            return json!({ "error": "outside the world" });
        }
        let cm = w.resource::<ColorMap>();
        let hash = w.resource::<PositionHash>();
        let comfort = w.resource::<ComfortMap>();

        let (tx, ty) = tile_of(IVec2::new(x as i32, y as i32));
        let phase = phase_of(maps::TileId((ty * ws.tiles_x() + tx) as u16), ws);

        let layers: Vec<Value> = Layer::ALL
            .iter()
            .map(|&l| {
                let mask = cm.layer(l).mask.get(x, y);
                let bits: Vec<Value> = (0..32u8)
                    .map(|b| {
                        let (r, g, bl) = swatch(b);
                        json!({ "b": b, "hex": hex_of(r, g, bl), "on": mask.contains(b) })
                    })
                    .collect();
                json!({
                    "layer": format!("{l:?}"),
                    "buckets": mask.iter().map(bucket_text).collect::<Vec<_>>(),
                    "mask": mask.0,
                    "bits": bits,
                    "in_range": cm.cell_has(l, x, y, self.range),
                })
            })
            .collect();

        let comfort_v: Vec<Value> = [CollisionLayer::Ground, CollisionLayer::Crowd]
            .iter()
            .map(|&cl| json!({ "layer": format!("{cl:?}"), "value": comfort.read(cl, x, y) }))
            .collect();

        // Entities whose footprint covers this texel, from the hash of each collision layer.
        let rect = TexRect { x0: x as i32, y0: y as i32, x1: x as i32 + 1, y1: y as i32 + 1 };
        let mut entities: Vec<Value> = Vec::new();
        let mut found = Vec::new();
        for h in hash.layers.iter() {
            h.query_rect(rect, &mut found);
            for &i in &found {
                let e = h.entry(i).entity;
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
            "tile": [tx, ty],
            "phase": phase,
            "layers": layers,
            "comfort": comfort_v,
            "entities": entities,
        })
    }
}
