//! Core tab: its own App (TimePlugin + CorePlugin), random entities with a host-only chance per
//! entity, an RNG strip, and the JSON for the panels.

use std::collections::VecDeque;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_time::{Real, Time, TimePlugin};
use ln_core::{
    rot_from_velocity, ChancePerSec, ColorRange, ColorRangeError, Curve, CorePlugin, HueSpan, Layer, Render, Rgba8, SimControl,
    SimRng, SimSpeed, SimStats, SimTick, TickSet, Transform2, Vec2, DT, TICK_HZ,
};
use serde_json::{json, Value};

use crate::{despawn_all, hex_of, log, swatch};

pub const SPARK_LEN: usize = 120;
pub const RNG_ROWS: usize = 32;
pub const RNG_COLS: usize = 120;

/// Ticks per sim second used by the chance bookkeeping.
const SECOND_TICKS: u64 = TICK_HZ as u64;

/// Host-only: a chance per sim second for one entity, and what it has produced so far.
#[derive(Component)]
pub struct HostChance {
    p: f32,
    chance: ChancePerSec,
    hit_this_second: bool,
    seconds: u32,
    seconds_with_hit: u32,
    rolls: u64,
    hits: u64,
}

impl HostChance {
    fn new(p: f32, every: u32) -> Self {
        Self {
            p,
            chance: ChancePerSec::new(p, every),
            hit_this_second: false,
            seconds: 0,
            seconds_with_hit: 0,
            rolls: 0,
            hits: 0,
        }
    }

    fn reset(&mut self, every: u32) {
        *self = Self::new(self.p, every);
    }
}

/// Drift velocity in metres per second. Moves the entity and sets its facing from it.
#[derive(Component, Clone, Copy, Debug)]
pub struct Drift(pub Vec2);

/// Speed below which the facing is kept (metres per second).
const FACING_MIN_SPEED: f32 = 0.05;

/// Moves every entity by its drift, bounces it off the world edges, and turns it to face its velocity.
fn drift_system(mut q: Query<(&mut Transform2, &mut Drift)>) {
    let (max_x, max_y) = (25.6f32, 16.0f32);
    for (mut t, mut d) in &mut q {
        t.pos += d.0 * DT;
        if t.pos.x < 0.0 || t.pos.x > max_x {
            d.0.x = -d.0.x;
            t.pos.x = t.pos.x.clamp(0.0, max_x);
        }
        if t.pos.y < 0.0 || t.pos.y > max_y {
            d.0.y = -d.0.y;
            t.pos.y = t.pos.y.clamp(0.0, max_y);
        }
        t.rot = rot_from_velocity(d.0, t.rot, FACING_MIN_SPEED);
    }
}

/// Roll every this many ticks (1, 3 or 10).
#[derive(Resource)]
pub struct ChanceEvery(pub u32);

/// One 32-entity row of random values per tick, newest last.
#[derive(Resource)]
pub struct RngStrip {
    rng: SimRng,
    rows: VecDeque<[u8; RNG_ROWS]>,
}

/// Rolls each entity's chance every n ticks and closes each entity's sim second on tick % 30 == 0.
fn chance_system(tick: Res<SimTick>, every: Res<ChanceEvery>, mut rng: Local<SimRng>, mut q: Query<&mut HostChance>) {
    let t = tick.0;
    let roll = t % every.0 as u64 == 0;
    let close = t % SECOND_TICKS == 0;
    for mut c in &mut q {
        if roll {
            c.rolls += 1;
            if c.chance.roll(&mut rng) {
                c.hits += 1;
                c.hit_this_second = true;
            }
        }
        if close {
            c.seconds += 1;
            if c.hit_this_second {
                c.seconds_with_hit += 1;
            }
            c.hit_this_second = false;
        }
    }
}

/// Each tick: base = next_u64, then one value per row from SimRng::derive(base, i).
fn rng_strip_system(mut strip: ResMut<RngStrip>) {
    let base = strip.rng.next_u64();
    let mut row = [0u8; RNG_ROWS];
    for (i, v) in row.iter_mut().enumerate() {
        *v = (SimRng::derive(base, i as u32).next_f32() * 255.0) as u8;
    }
    if strip.rows.len() == RNG_COLS {
        strip.rows.pop_front();
    }
    strip.rows.push_back(row);
}

/// Shared range editor input, checked the same way for both tabs.
pub fn range_from(hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) -> Result<ColorRange, String> {
    let r = ColorRange {
        hue: if hue { Some(HueSpan { min: hmin, max: hmax }) } else { None },
        val_min: vmin,
        val_max: vmax,
        include_grey: grey,
    };
    r.validate().map(|_| r).map_err(|e| match e {
        ColorRangeError::HueOutOfRange => "hue must be 0 to 1535".to_string(),
        ColorRangeError::ValuesReversed => "V min must not exceed V max".to_string(),
        ColorRangeError::Empty => "pick hue, grey or both".to_string(),
    })
}

pub struct CoreHost {
    pub app: App,
    spark: VecDeque<u32>,
    dropped: f64,
    cap_clock: f64,
    /// Set when the tab was switched back to; the first frame's real delta covers the time away.
    pub resumed: bool,
}

impl CoreHost {
    pub fn new(n: u32, seed: u64) -> Self {
        let mut app = App::new();
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed })
            .insert_resource(ChanceEvery(1))
            .insert_resource(RngStrip { rng: SimRng::from_seed(seed ^ 0x5EED), rows: VecDeque::new() })
            .add_systems(FixedUpdate, (chance_system, rng_strip_system).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, drift_system.in_set(TickSet::Physics));
        let mut host = CoreHost { app, spark: VecDeque::new(), dropped: 0.0, cap_clock: 1.0, resumed: true };
        host.respawn(n, seed);
        host
    }

    /// Despawns everything and spawns n entities, drawn in the order of the spec (core.html, test entities).
    pub fn respawn(&mut self, n: u32, seed: u64) {
        let every = self.app.world().resource::<ChanceEvery>().0;
        let world = self.app.world_mut();
        despawn_all(world);
        let mut rng = SimRng::from_seed(seed);
        for _ in 0..n {
            let rgb = Rgba8::rgb(
                rng.range_u32(0, 256) as u8,
                rng.range_u32(0, 256) as u8,
                rng.range_u32(0, 256) as u8,
            );
            let layer = Layer::ALL[rng.range_u32(0, 4) as usize];
            let size = rng.range_f32(0.25, 4.5);
            let pos = Vec2::new(rng.range_f32(0.0, 25.6), rng.range_f32(0.0, 16.0));
            let p = rng.range_f32(0.0, 0.5);
            let drift = Vec2::new(rng.range_f32(-0.8, 0.8), rng.range_f32(-0.8, 0.8));
            world.spawn((
                Transform2 { pos, size, layer, rot: 0.0 },
                Render::new(rgb),
                HostChance::new(p, every),
                Drift(drift),
            ));
        }
        log::push("info", format!("core: spawned {n} entities, seed {seed}"));
    }

    /// Changing n rebuilds every chance and starts the counts again.
    pub fn set_chance_every(&mut self, n: u32) {
        let n = n.max(1);
        let world = self.app.world_mut();
        world.insert_resource(ChanceEvery(n));
        for mut c in world.query::<&mut HostChance>().iter_mut(world) {
            c.reset(n);
        }
        log::push("info", format!("core: chance rolled every {n} tick(s)"));
    }

    /// One app.update() and the per-frame bookkeeping for the clock panel.
    pub fn update(&mut self) {
        self.app.update();
        if self.resumed {
            self.resumed = false;
            return;
        }
        let stats = *self.app.world().resource::<SimStats>();
        let real = self.app.world().resource::<Time<Real>>().delta_secs_f64();
        let speed = self.app.world().resource::<SimSpeed>().factor();
        let paused = self.app.world().resource::<SimControl>().paused;
        if self.spark.len() == SPARK_LEN {
            self.spark.pop_front();
        }
        self.spark.push_back(stats.ticks_last_frame);
        if !paused && stats.cap_hit {
            // Ticks the real time asked for, minus the ticks that ran.
            let ideal = real * speed * TICK_HZ;
            self.dropped += (ideal - stats.ticks_last_frame as f64).max(0.0);
            if self.cap_clock >= 1.0 {
                log::push("warn", format!("core: cap hit, {} ticks this frame", stats.ticks_last_frame));
                self.cap_clock = 0.0;
            }
        }
        self.cap_clock += real;
    }

    pub fn entities(&self) -> usize {
        self.app.world().iter_entities().count()
    }

    /// Clock, buckets, chance, RNG strip and curves in one JSON object.
    pub fn panels(&mut self) -> Value {
        let (tick, stats, speed, paused) = {
            let w = self.app.world();
            (
                w.resource::<SimTick>().0,
                *w.resource::<SimStats>(),
                w.resource::<SimSpeed>().label(),
                w.resource::<SimControl>().paused,
            )
        };
        let every = self.app.world().resource::<ChanceEvery>().0;
        let world = self.app.world_mut();

        let mut counts = [0u32; 32];
        let mut total = 0u32;
        for r in world.query::<&Render>().iter(world) {
            counts[r.bucket() as usize] += 1;
            total += 1;
        }
        let buckets: Vec<Value> = (0..32u8)
            .map(|b| {
                let (r, g, bl) = swatch(b);
                json!({ "b": b, "hex": hex_of(r, g, bl), "count": counts[b as usize] })
            })
            .collect();

        // Five p bins of 0.1 each. Observed = seconds with a hit / sim seconds.
        let mut bins = [(0u32, 0.0f64, 0u64, 0u64, 0u64, 0u64); 5];
        for c in world.query::<&HostChance>().iter(world) {
            let b = ((c.p * 10.0) as usize).min(4);
            let e = &mut bins[b];
            e.0 += 1;
            e.1 += c.p as f64;
            e.2 += c.seconds as u64;
            e.3 += c.seconds_with_hit as u64;
            e.4 += c.rolls;
            e.5 += c.hits;
        }
        let chance: Vec<Value> = bins
            .iter()
            .enumerate()
            .map(|(b, e)| {
                let mean = if e.0 > 0 { Some(e.1 / e.0 as f64) } else { None };
                let observed = if e.2 > 0 { Some(e.3 as f64 / e.2 as f64) } else { None };
                json!({
                    "lo": b as f64 * 0.1,
                    "hi": (b + 1) as f64 * 0.1,
                    "entities": e.0,
                    "mean_p": mean,
                    "observed": observed,
                    "rolls": e.4,
                    "hits": e.5,
                })
            })
            .collect();



        let rng: Vec<Vec<u8>> = self.app.world().resource::<RngStrip>().rows.iter().map(|r| r.to_vec()).collect();

        let lin = Curve::linear();
        let sq = Curve::square();
        let samples = |c: &Curve| -> Vec<f32> { (0..=100).map(|x| c.sample(x as f32)).collect() };

        json!({
            "clock": {
                "tick": tick,
                "sim_s": tick as f64 / TICK_HZ,
                "ticks_frame": stats.ticks_last_frame,
                "achieved": stats.achieved_speed,
                "cap_hit": stats.cap_hit,
                "dropped": self.dropped.round() as u64,
                "speed": speed,
                "paused": paused,
                "spark": self.spark.iter().copied().collect::<Vec<u32>>(),
            },
            "entities": total,
            "buckets": buckets,
            "chance": { "every": every, "bins": chance },
            "rng": rng,
            "curves": { "linear": samples(&lin), "square": samples(&sq) },
        })
    }

    /// Entities for the world canvas, drawn every frame: flat [x m, y m, size texels, facing rad,
    /// bucket] per entity.
    pub fn world_floats(&mut self) -> Vec<f32> {
        let world = self.app.world_mut();
        let mut out = Vec::new();
        for (t, r) in world.query::<(&Transform2, &Render)>().iter(world) {
            out.extend_from_slice(&[t.pos.x, t.pos.y, t.size, t.rot, r.bucket() as f32]);
        }
        out
    }

    /// Range editor: the buckets of to_mask(), entities in them, and entities where contains() holds.
    pub fn range(&mut self, hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) -> Value {
        let r = match range_from(hmin, hmax, vmin, vmax, hue, grey) {
            Ok(r) => r,
            Err(e) => return json!({ "ok": false, "error": e }),
        };
        let mask = r.to_mask();
        let world = self.app.world_mut();
        let (mut in_mask, mut exact) = (0u32, 0u32);
        for rd in world.query::<&Render>().iter(world) {
            if mask.contains(rd.bucket()) {
                in_mask += 1;
            }
            if r.contains(rd.color()) {
                exact += 1;
            }
        }
        let buckets: Vec<u8> = mask.iter().collect();
        json!({ "ok": true, "error": null, "buckets": buckets, "in_mask": in_mask, "exact": exact })
    }
}

/// The typed curve: "0,1 20,0.64 ..." sampled at x = 0..=100.
pub fn curve_text(text: &str) -> Value {
    let mut pts = Vec::new();
    for tok in text.split_whitespace() {
        let parsed = tok.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)));
        match parsed {
            Some(p) => pts.push(p),
            None => return json!({ "samples": null, "error": format!("'{tok}' is not x,y") }),
        }
    }
    match Curve::new(&pts) {
        Ok(c) => {
            let samples: Vec<f32> = (0..=100).map(|x| c.sample(x as f32)).collect();
            json!({ "samples": samples, "error": null })
        }
        Err(e) => json!({ "samples": null, "error": e.to_string() }),
    }
}
