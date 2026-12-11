//! testbed: a dev-only page that runs core and maps headless in the browser.
//! Trunk builds this crate to WASM; index.html calls the exported functions below.
//! Native builds compile the same code, but `main` does nothing.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod core_host;
mod log;
mod maps_host;

use std::cell::RefCell;

use core_host::{curve_text, CoreHost};
use ln_core::{SimControl, SimSpeed, SimTick, SimStats, TICK_HZ, GREY_COLUMN, column_hues};
use maps_host::MapsHost;
use wasm_bindgen::prelude::*;
use bevy_ecs::prelude::*;
use ln_core::Transform2;
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_N: u32 = 2000;
const DEFAULT_SEED: u64 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Core,
    Maps,
}

struct Host {
    tab: Tab,
    n: u32,
    seed: u64,
    core: CoreHost,
    maps: MapsHost,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Host) -> R) -> R {
    HOST.with(|h| {
        let mut h = h.borrow_mut();
        let host = h.as_mut().expect("start() must be called first");
        f(host)
    })
}

/// Hex colour for an (r, g, b) triple.
pub fn hex_of(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Display colour of a bucket: the column's middle hue at full saturation, V = 64 x row + 48;
/// the grey column is V = 64 x row + 32.
pub fn swatch(bucket: u8) -> (u8, u8, u8) {
    let row = (bucket / 8) as u32;
    let col = bucket % 8;
    if col == GREY_COLUMN {
        let v = (64 * row + 32) as u8;
        return (v, v, v);
    }
    let (lo, hi) = column_hues(col);
    let h = (lo as f32 + hi as f32) / 2.0;
    hue_rgb(h, (64 * row + 48) as f32)
}

/// Hue on 0..1536 (red 0, yellow 256, green 512, cyan 768, blue 1024, magenta 1280), full saturation.
fn hue_rgb(h: f32, v: f32) -> (u8, u8, u8) {
    let s = ((h / 256.0).floor() as u32).min(5);
    let f = (h - s as f32 * 256.0) / 256.0;
    let (r, g, b) = match s {
        0 => (1.0, f, 0.0),
        1 => (1.0 - f, 1.0, 0.0),
        2 => (0.0, 1.0, f),
        3 => (0.0, 1.0 - f, 1.0),
        4 => (f, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - f),
    };
    ((r * v).round() as u8, (g * v).round() as u8, (b * v).round() as u8)
}

/// Removes every entity with a Transform2 (both hosts use it for respawn).
pub fn despawn_all(world: &mut World) {
    let ids: Vec<Entity> = world.query_filtered::<Entity, With<Transform2>>().iter(world).collect();
    for e in ids {
        world.despawn(e);
    }
}

/// Maps a slider value to the nearest speed preset.
fn speed_of(x: f64) -> SimSpeed {
    if x < 0.75 {
        SimSpeed::X0_5
    } else if x < 1.5 {
        SimSpeed::X1
    } else if x < 2.5 {
        SimSpeed::X2
    } else if x < 3.5 {
        SimSpeed::X3
    } else {
        SimSpeed::X4
    }
}

#[wasm_bindgen]
pub fn start() {
    console_error_panic_hook::set_once();
    let host = Host {
        tab: Tab::Core,
        n: DEFAULT_N,
        seed: DEFAULT_SEED,
        core: CoreHost::new(DEFAULT_N, DEFAULT_SEED),
        maps: MapsHost::new(DEFAULT_N, DEFAULT_SEED),
    };
    HOST.with(|h| *h.borrow_mut() = Some(host));
    log::push("info", "testbed started");
}

#[wasm_bindgen]
pub fn set_tab(tab: &str) {
    with(|h| {
        let t = match tab {
            "core" => Tab::Core,
            "maps" => Tab::Maps,
            _ => return,
        };
        if t != h.tab {
            h.tab = t;
            // Only the active app runs; the first frame back must not count the time away.
            h.core.resumed = true;
            h.maps.resumed = true;
            log::push("info", format!("tab: {tab}"));
        }
    });
}

/// One app.update() on the active tab, then busy-waits lag_ms (the page's frame lag).
#[wasm_bindgen]
pub fn frame(lag_ms: f64) {
    let updated = with(|h| match h.tab {
        Tab::Core => {
            h.core.update();
            true
        }
        Tab::Maps => {
            h.maps.update();
            true
        }
    });
    if updated && lag_ms > 0.0 {
        let until = bevy_platform::time::Instant::now() + Duration::from_secs_f64(lag_ms / 1000.0);
        while bevy_platform::time::Instant::now() < until {}
    }
}

#[wasm_bindgen]
pub fn set_speed(x: f64) {
    with(|h| {
        let s = speed_of(x);
        for app in [&mut h.core.app, &mut h.maps.app] {
            *app.world_mut().resource_mut::<SimSpeed>() = s;
        }
        log::push("info", format!("speed {}", s.label()));
    });
}

#[wasm_bindgen]
pub fn set_paused(p: bool) {
    with(|h| {
        for app in [&mut h.core.app, &mut h.maps.app] {
            app.world_mut().resource_mut::<SimControl>().paused = p;
        }
        log::push("info", if p { "paused" } else { "running" });
    });
}

/// Pauses and queues one tick on the active app.
#[wasm_bindgen]
pub fn step() {
    with(|h| {
        let app = match h.tab {
            Tab::Core => &mut h.core.app,
            Tab::Maps => &mut h.maps.app,
        };
        app.world_mut().resource_mut::<SimControl>().step();
    });
}

/// Despawns everything in both worlds and spawns n random entities in each.
#[wasm_bindgen]
pub fn respawn(n: u32, seed: u64) {
    with(|h| {
        let n = n.clamp(10, 20_000);
        h.n = n;
        h.seed = seed;
        h.core.respawn(n, seed);
        h.maps.respawn(n, seed);
    });
}

/// JSON for the top bar: tick, sim seconds, ticks this frame, achieved speed, cap hit, entities,
/// and the fill metrics when the maps tab is active.
#[wasm_bindgen]
pub fn status() -> String {
    with(|h| {
        let (app_entities, tab) = match h.tab {
            Tab::Core => (h.core.entities(), "core"),
            Tab::Maps => (h.maps.entities(), "maps"),
        };
        let app = match h.tab {
            Tab::Core => &h.core.app,
            Tab::Maps => &h.maps.app,
        };
        let w = app.world();
        let tick = w.resource::<SimTick>().0;
        let stats = *w.resource::<SimStats>();
        let mut v: Value = json!({
            "tab": tab,
            "tick": tick,
            "sim_s": tick as f64 / TICK_HZ,
            "ticks_this_frame": stats.ticks_last_frame,
            "achieved": stats.achieved_speed,
            "cap_hit": stats.cap_hit,
            "paused": w.resource::<SimControl>().paused,
            "speed": w.resource::<SimSpeed>().label(),
            "entities": app_entities,
            "n": h.n,
            "seed": h.seed,
        });
        if h.tab == Tab::Maps {
            let m = h.maps.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        v.to_string()
    })
}

#[wasm_bindgen]
pub fn log_since(seq: u32) -> String {
    log::since(seq).to_string()
}

#[wasm_bindgen]
pub fn core_panels() -> String {
    with(|h| h.core.panels().to_string())
}

#[wasm_bindgen]
pub fn core_range(hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) -> String {
    with(|h| h.core.range(hmin, hmax, vmin, vmax, hue, grey).to_string())
}

#[wasm_bindgen]
pub fn core_chance_every(n: u32) {
    with(|h| h.core.set_chance_every(n));
}

#[wasm_bindgen]
pub fn core_curve(text: &str) -> String {
    curve_text(text).to_string()
}

/// RGBA bytes, 256 x 160, for putImageData. view: composite | layer | seen | range | hash | comfort.
#[wasm_bindgen]
pub fn maps_view(view: &str, opt: u32) -> Vec<u8> {
    with(|h| h.maps.view(view, opt))
}

#[wasm_bindgen]
pub fn maps_set_range(hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) {
    with(|h| h.maps.set_range(hmin, hmax, vmin, vmax, hue, grey));
}

#[wasm_bindgen]
pub fn maps_inspect(x: u32, y: u32) -> String {
    with(|h| h.maps.inspect(x, y).to_string())
}

fn main() {}
