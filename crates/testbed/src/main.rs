//! testbed: a dev-only page that runs core and maps headless in the browser.
//! Trunk builds this crate to WASM; index.html calls the exported functions below.
//! Native builds compile the same code, but `main` does nothing.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod actions_host;
mod creatures_host;
mod ai_host;
mod core_host;
mod dna_host;
mod grass_host;
mod log;
mod lod_host;
mod maps_host;
mod needs_host;
mod paths_host;
mod physics_host;
mod stats_host;
mod vision_host;

use std::cell::RefCell;

use actions_host::ActionsHost;
use creatures_host::CreaturesHost;
use ai_host::AiHost;
use dna_host::DnaHost;
use grass_host::GrassHost;
use core_host::{curve_text, CoreHost};
use ln_core::{SimControl, SimSpeed, SimTick, SimStats, TICK_HZ, GREY_COLUMN, column_hues};
use maps::CollisionLayer;
use lod_host::{LodConfig, LodHost, lod_config_text};
use maps_host::MapsHost;
use needs_host::NeedsHost;
use paths_host::PathsHost;
use physics_host::PhysicsHost;
use stats_host::StatsHost;
use vision_host::VisionHost;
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
    Physics,
    Paths,
    Vision,
    Stats,
    Needs,
    Actions,
    Dna,
    Ai,
    Grass,
    Lod,
    Creatures,
}

struct Host {
    tab: Tab,
    n: u32,
    seed: u64,
    core: CoreHost,
    maps: MapsHost,
    physics: PhysicsHost,
    paths: PathsHost,
    vision: VisionHost,
    stats: StatsHost,
    needs: NeedsHost,
    actions: ActionsHost,
    dna: DnaHost,
    ai: AiHost,
    grass: GrassHost,
    lod: LodHost,
    creatures: CreaturesHost,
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
        maps: MapsHost::new(DEFAULT_N, DEFAULT_SEED, true),
        physics: PhysicsHost::new(DEFAULT_N, DEFAULT_SEED),
        paths: PathsHost::new(DEFAULT_N, DEFAULT_SEED),
        vision: VisionHost::new(DEFAULT_N, DEFAULT_SEED),
        stats: StatsHost::new(200, DEFAULT_SEED),
        needs: NeedsHost::new(150, DEFAULT_SEED),
        actions: ActionsHost::new(150, DEFAULT_SEED),
        dna: DnaHost::new(150, DEFAULT_SEED),
        ai: AiHost::new(150, DEFAULT_SEED),
        grass: GrassHost::new(DEFAULT_SEED),
        lod: LodHost::new(2000, DEFAULT_SEED),
        creatures: CreaturesHost::new(DEFAULT_SEED),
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
            "physics" => Tab::Physics,
            "paths" => Tab::Paths,
            "vision" => Tab::Vision,
            "stats" => Tab::Stats,
            "needs" => Tab::Needs,
            "actions" => Tab::Actions,
            "dna" => Tab::Dna,
            "ai" => Tab::Ai,
            "grass" => Tab::Grass,
            "lod" => Tab::Lod,
            "creatures" => Tab::Creatures,
            _ => return,
        };
        if t != h.tab {
            h.tab = t;
            // Only the active app runs; the first frame back must not count the time away.
            h.core.resumed = true;
            h.maps.resumed = true;
            h.physics.resumed = true;
            h.paths.resumed = true;
            h.vision.resumed = true;
            h.stats.resumed = true;
            h.needs.resumed = true;
            h.actions.resumed = true;
            h.dna.resumed = true;
            h.ai.resumed = true;
            h.grass.resumed = true;
            h.lod.resumed = true;
            h.creatures.resumed = true;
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
        Tab::Physics => {
            h.physics.update();
            true
        }
        Tab::Paths => {
            h.paths.update();
            true
        }
        Tab::Vision => {
            h.vision.update();
            true
        }
        Tab::Stats => {
            h.stats.update();
            true
        }
        Tab::Needs => {
            h.needs.update();
            true
        }
        Tab::Actions => {
            h.actions.update();
            true
        }
        Tab::Dna => {
            h.dna.update();
            true
        }
        Tab::Ai => {
            h.ai.update();
            true
        }
        Tab::Grass => {
            h.grass.update();
            true
        }
        Tab::Creatures => {
            h.creatures.update();
            true
        }
        Tab::Lod => {
            h.lod.update();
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
        for app in [&mut h.core.app, &mut h.maps.app, &mut h.physics.app, &mut h.paths.app, &mut h.vision.app, &mut h.stats.app, &mut h.needs.app, &mut h.actions.app, &mut h.dna.app, &mut h.ai.app, &mut h.grass.app, &mut h.lod.app, &mut h.creatures.app] {
            *app.world_mut().resource_mut::<SimSpeed>() = s;
        }
        log::push("info", format!("speed {}", s.label()));
    });
}

#[wasm_bindgen]
pub fn set_paused(p: bool) {
    with(|h| {
        for app in [&mut h.core.app, &mut h.maps.app, &mut h.physics.app, &mut h.paths.app, &mut h.vision.app, &mut h.stats.app, &mut h.needs.app, &mut h.actions.app, &mut h.dna.app, &mut h.ai.app, &mut h.grass.app, &mut h.lod.app, &mut h.creatures.app] {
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
            Tab::Physics => &mut h.physics.app,
            Tab::Paths => &mut h.paths.app,
            Tab::Vision => &mut h.vision.app,
            Tab::Stats => &mut h.stats.app,
            Tab::Needs => &mut h.needs.app,
            Tab::Actions => &mut h.actions.app,
            Tab::Dna => &mut h.dna.app,
            Tab::Ai => &mut h.ai.app,
            Tab::Grass => &mut h.grass.app,
            Tab::Lod => &mut h.lod.app,
            Tab::Creatures => &mut h.creatures.app,
        };
        app.world_mut().resource_mut::<SimControl>().step();
    });
}

/// Despawns everything in every tab's world and spawns n random entities in each.
#[wasm_bindgen]
pub fn respawn(n: u32, seed: u64) {
    with(|h| {
        let n = n.clamp(10, 20_000);
        h.n = n;
        h.seed = seed;
        h.core.respawn(n, seed);
        h.maps.respawn(n, seed);
        h.physics.respawn(n, seed);
        h.paths.respawn(n, seed);
        // Vision: no cap; a large N shows the scan cost in the metrics. Paths and Stats keep their own N.
        h.vision.respawn(n, seed);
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
            Tab::Physics => (h.physics.entities(), "physics"),
            Tab::Paths => (h.paths.entities(), "paths"),
            Tab::Vision => (h.vision.entities(), "vision"),
            Tab::Stats => (h.stats.entities(), "stats"),
            Tab::Needs => (h.needs.entities(), "needs"),
            Tab::Actions => (h.actions.entities(), "actions"),
            Tab::Dna => (h.dna.entities(), "dna"),
            Tab::Ai => (h.ai.entities(), "ai"),
            Tab::Grass => (h.grass.entities(), "grass"),
            Tab::Lod => (h.lod.entities(), "lod"),
            Tab::Creatures => (h.creatures.entities(), "creatures"),
        };
        let app = match h.tab {
            Tab::Core => &h.core.app,
            Tab::Maps => &h.maps.app,
            Tab::Physics => &h.physics.app,
            Tab::Paths => &h.paths.app,
            Tab::Vision => &h.vision.app,
            Tab::Stats => &h.stats.app,
            Tab::Needs => &h.needs.app,
            Tab::Actions => &h.actions.app,
            Tab::Dna => &h.dna.app,
            Tab::Ai => &h.ai.app,
            Tab::Grass => &h.grass.app,
            Tab::Lod => &h.lod.app,
            Tab::Creatures => &h.creatures.app,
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
        if h.tab == Tab::Physics {
            let m = h.physics.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Paths {
            let m = h.paths.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Vision {
            let m = h.vision.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Stats {
            let m = h.stats.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Needs {
            let m = h.needs.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Actions {
            let m = h.actions.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Ai {
            let m = h.ai.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Dna {
            let m = h.dna.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        if h.tab == Tab::Grass {
            let m = h.grass.metrics();
            if let (Value::Object(base), Value::Object(extra)) = (&mut v, m) {
                base.extend(extra);
            }
        }
        v.to_string()
    })
}

/// Physics tab, one map at the picked level. view: density | push; opt: 0 Ground, 1 Crowd; dmax: the value that is white.
#[wasm_bindgen]
pub fn physics_view(view: &str, opt: u32, dmax: f32) -> Vec<u8> {
    with(|h| h.physics.view(view, opt, dmax))
}

/// Physics tab: the bodies and rocks of one layer (0 Ground, 1 Crowd), RGBA.
#[wasm_bindgen]
pub fn physics_entities(opt: u32) -> Vec<u8> {
    with(|h| physics_host::entities_view(&mut h.physics.app, opt))
}

/// Flattened x, y, dx, dy, magnitude every 8 cells at the picked level, for the push arrows.
#[wasm_bindgen]
pub fn physics_arrows(opt: u32) -> Vec<f32> {
    with(|h| h.physics.arrows(opt))
}

/// Applies all six PhysicsConfig fields at once.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn physics_set_config(push: f32, max_push: f32, move_gain: f32, arrive: f32, jitter: f32, bank: f32, stabilise: f32, settle: f32, edge_share: f32) {
    with(|h| h.physics.set_config(push, max_push, move_gain, arrive, jitter, bank, stabilise, settle, edge_share));
}

/// The level the maps are shown at, 0..=3 (all four are filled every tick).
#[wasm_bindgen]
pub fn physics_set_level(level: u32) {
    with(|h| h.physics.set_level(level));
}

/// min_turn_speed (m/s) and max_turn_rad_s (0 off).
#[wasm_bindgen]
pub fn physics_set_turn(min_turn_speed: f32, max_turn_rad_s: f32) {
    with(|h| h.physics.set_turn(min_turn_speed, max_turn_rad_s));
}

/// "random", "pileup" or "wall".
#[wasm_bindgen]
pub fn physics_preset(name: &str) {
    with(|h| h.physics.preset(name));
}

/// Gives every moving body of the chosen layer (0 Ground, 1 Crowd) a MoveIntent to (x, y) metres.
#[wasm_bindgen]
pub fn physics_click(x: f32, y: f32, speed: f32, layer: u32) {
    with(|h| {
        let l = if layer == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
        h.physics.click(x, y, speed, l);
    });
}

#[wasm_bindgen]
pub fn physics_clear_intents() {
    with(|h| h.physics.clear_intents());
}

/// Paths tab. Own body count and seed (not the top bar's N).
#[wasm_bindgen]
pub fn paths_respawn(n: u32, seed: u64) {
    with(|h| h.paths.respawn(n.clamp(10, 2_000), seed));
}

/// Left click: every moving body of the chosen layer (0 Ground, 1 Crowd) gets a PathRequest to (x, y) metres.
#[wasm_bindgen]
pub fn paths_click(x: f32, y: f32, speed: f32, layer: u32) {
    with(|h| {
        let l = if layer == 0 { CollisionLayer::Ground } else { CollisionLayer::Crowd };
        h.paths.click(x, y, speed, l);
    });
}

/// Right click: clears every request, path and intent.
/// Wander mode: on/off, goal range (m), seconds between one body's goals, speed (m/s).
#[wasm_bindgen]
pub fn paths_set_wander(on: bool, range: f32, every_s: f32, speed: f32) {
    with(|h| h.paths.set_wander(on, range, every_s, speed));
}

/// The route grid shown, 0..=3 (all four are filled every tick).
#[wasm_bindgen]
pub fn paths_set_level(level: u32) {
    with(|h| h.paths.set_level(level));
}

/// Size in cells of the walkers spawned by the next respawn; 0 restores the random sizes.
#[wasm_bindgen]
pub fn paths_set_body_size(cells: f32) {
    with(|h| h.paths.set_body_size(cells));
}

#[wasm_bindgen]
pub fn paths_clear() {
    with(|h| h.paths.clear());
}

/// Shift click (high = true): a high rock (BOTH). Alt click: a small rock (GROUND). At (x, y) metres.
#[wasm_bindgen]
pub fn paths_place_rock(x: f32, y: f32, high: bool) {
    with(|h| h.paths.place_rock(x, y, high));
}

#[wasm_bindgen]
pub fn paths_set_config(block_density: f32, budget: u32, fast_path_cost: f32) {
    with(|h| h.paths.set_config(block_density, budget, fast_path_cost));
}

/// RGBA bytes, 256 x 160 texels: nav shade of the chosen layer (0 Ground, 1 Crowd) and its bodies.
#[wasm_bindgen]
pub fn paths_view(opt: u32) -> Vec<u8> {
    with(|h| h.paths.view(opt))
}

/// Paths tab: the bodies and rocks of one layer (0 Ground, 1 Crowd), RGBA.
#[wasm_bindgen]
pub fn paths_entities(opt: u32) -> Vec<u8> {
    with(|h| physics_host::entities_view(&mut h.paths.app, opt))
}

/// JSON array of the chosen layer's bodies with their paths (metres).
#[wasm_bindgen]
pub fn paths_data(opt: u32) -> String {
    with(|h| h.paths.paths(opt).to_string())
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
pub fn core_world() -> Vec<f32> {
    with(|h| h.core.world_floats())
}

/// Display colours of the 32 buckets, as hex strings (JSON array).
#[wasm_bindgen]
pub fn bucket_palette() -> String {
    let hex: Vec<String> = (0..32u8).map(|b| {
        let (r, g, bl) = swatch(b);
        hex_of(r, g, bl)
    }).collect();
    serde_json::to_string(&hex).unwrap_or_default()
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

/// RGBA bytes, 256 x 160, for putImageData. view: colour | hash | comfort | nutrition | rocks.
/// groups: 0 Lower, 1 Higher, 2 Both. level 0..=3: the texture level shown at each cell.
#[wasm_bindgen]
pub fn maps_view(view: &str, groups: u32, level: u32) -> Vec<u8> {
    with(|h| h.maps.view(view, groups, level))
}

/// LOD on or off (rebuilds the maps App).
#[wasm_bindgen]
pub fn maps_set_lod(on: bool) {
    with(|h| h.maps.set_lod(on));
}

/// Viewport centre in cells and zoom in px per cell (clamped to the LOD zoom range).
#[wasm_bindgen]
pub fn maps_set_viewport(cx: f32, cy: f32, zoom: f32) {
    with(|h| h.maps.set_viewport(cx, cy, zoom));
}

#[wasm_bindgen]
pub fn maps_set_grass_hide(hide: f32) {
    with(|h| h.maps.set_grass_hide(hide));
}

/// Pass toggles: grass and rock colour passes on or off.
#[wasm_bindgen]
pub fn maps_set_passes(grass: bool, rock: bool) {
    with(|h| h.maps.set_passes(grass, rock));
}

/// The LOD zoom range and screen size (px), for the page sliders and the viewport rectangle.
#[wasm_bindgen]
pub fn maps_info() -> String {
    with(|h| h.maps.info().to_string())
}

#[wasm_bindgen]
pub fn maps_set_range(hmin: u16, hmax: u16, vmin: u8, vmax: u8, hue: bool, grey: bool) {
    with(|h| h.maps.set_range(hmin, hmax, vmin, vmax, hue, grey));
}

#[wasm_bindgen]
pub fn maps_inspect(x: u32, y: u32, level: u32) -> String {
    with(|h| h.maps.inspect(x, y, level).to_string())
}

/// Vision tab. Own count and seed.
/// The level the map is shown at, 0..=3 (all four are filled every tick).
#[wasm_bindgen]
pub fn vision_set_level(level: u32) {
    with(|h| h.vision.set_level(level));
}

#[wasm_bindgen]
pub fn vision_respawn(n: u32, seed: u64) {
    with(|h| h.vision.respawn(n.clamp(3, 20_000), seed));
}

/// Left click: the creature nearest to (x, y) metres is selected.
#[wasm_bindgen]
pub fn vision_select(x: f32, y: f32) {
    with(|h| h.vision.select(x, y));
}

/// Right click: clears the selection.
#[wasm_bindgen]
pub fn vision_deselect() {
    with(|h| h.vision.deselect());
}

/// Shift click: a 1-texel probe of the selected creature's target 0 colour at (x, y) metres.
#[wasm_bindgen]
pub fn vision_probe(x: f32, y: f32) {
    with(|h| h.vision.probe(x, y));
}

/// Slice interval (1 to 30 ticks) and range scale (0.5 to 2).
#[wasm_bindgen]
pub fn vision_set_config(every: u32, scale: f32) {
    with(|h| h.vision.set_config(every, scale));
}

/// The colours creatures see in one group (0 Lower, 1 Higher) at the picked level, RGBA.
#[wasm_bindgen]
pub fn vision_view(group: u32) -> Vec<u8> {
    with(|h| h.vision.view(group))
}

/// The entities of one group (0 Lower, 1 Higher), RGBA.
#[wasm_bindgen]
pub fn vision_entities(group: u32) -> Vec<u8> {
    with(|h| h.vision.entities_view(group))
}

/// Stats tab. Own count and seed; the top bar's N is for the other tabs.
/// The level the map is shown at, 0..=3 (all four are filled every tick).
#[wasm_bindgen]
pub fn stats_set_level(level: u32) {
    with(|h| h.stats.set_level(level));
}

#[wasm_bindgen]
pub fn stats_respawn(n: u32, seed: u64) {
    with(|h| h.stats.respawn(n, seed));
}

/// Left click: the creature nearest to (x, y) metres is selected.
#[wasm_bindgen]
pub fn stats_select(x: f32, y: f32) {
    with(|h| h.stats.select(x, y));
}

/// Right click: clears the selection.
#[wasm_bindgen]
pub fn stats_deselect() {
    with(|h| h.stats.deselect());
}

/// Shift click: a bite of food for creatures within 1 m of (x, y) metres.
#[wasm_bindgen]
pub fn stats_drop_food(x: f32, y: f32) {
    with(|h| h.stats.drop_food(x, y));
}

/// The seven StatsConfig intervals (ticks) and the rate scale.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn stats_set_config(safety: u32, comfort: u32, social: u32, toilet: u32, nutrition: u32, communication: u32, health: u32, scale: f32) {
    with(|h| h.stats.set_config([safety, comfort, social, toilet, nutrition, communication, health], scale));
}

/// The comfort map of a layer (0 Ground, 1 Crowd) at the picked level, RGBA.
#[wasm_bindgen]
pub fn stats_view(layer: u32) -> Vec<u8> {
    with(|h| h.stats.view(layer))
}

/// The bodies, RGBA. mode: "colour" or "stat" (stat = stat index).
#[wasm_bindgen]
pub fn stats_entities(mode: &str, stat: u32) -> Vec<u8> {
    with(|h| h.stats.entities_view(mode, stat))
}

/// JSON array of every creature: {x, y, size, c (hex), dead, sel}. Metres.
#[wasm_bindgen]
pub fn stats_creatures() -> String {
    with(|h| h.stats.creatures().to_string())
}

/// JSON of the selected creature (stats, dangers, sparkline history), or null.
#[wasm_bindgen]
pub fn stats_selected() -> String {
    with(|h| h.stats.selected().to_string())
}

/// JSON array of every creature: {x, y, r (texels), s (state code), sel}. Metres.
#[wasm_bindgen]
pub fn vision_creatures() -> String {
    with(|h| h.vision.creatures().to_string())
}

/// JSON of the selected creature, or null.
#[wasm_bindgen]
pub fn vision_selected() -> String {
    with(|h| h.vision.selected().to_string())
}

/// Needs tab. Own count and seed; the top bar's N is for the other tabs.
#[wasm_bindgen]
pub fn needs_respawn(n: u32, seed: u64) {
    with(|h| h.needs.respawn(n, seed));
}

/// Left click: the creature nearest to (x, y) metres is selected.
#[wasm_bindgen]
pub fn needs_select(x: f32, y: f32) {
    with(|h| h.needs.select(x, y));
}

/// Right click: clears the selection.
#[wasm_bindgen]
pub fn needs_deselect() {
    with(|h| h.needs.deselect());
}

/// Re-score interval (ticks), idle threshold, stickiness, Safety drop, food per sim s.
#[wasm_bindgen]
pub fn needs_set_config(every: u32, idle: f32, stickiness: f32, safety_drop: f32, food: f32) {
    with(|h| h.needs.set_config(every, idle, stickiness, safety_drop, food));
}

/// Level picker: that LOD level (0 coarsest ..= 3 finest) is the finest everywhere on the map.
#[wasm_bindgen]
pub fn needs_set_level(level: u32) {
    with(|h| h.needs.set_level(level));
}

/// Long-range vision on or off; cells is its range in cells.
#[wasm_bindgen]
pub fn needs_set_long(on: bool, cells: u32) {
    with(|h| h.needs.set_long(on, cells));
}

/// RGBA bytes, 256 x 160. mode: "species" or "action".
#[wasm_bindgen]
pub fn needs_view(mode: &str) -> Vec<u8> {
    with(|h| h.needs.view(mode))
}

/// RGBA bytes, 256 x 160: the colour map of one group (0 Lower, 1 Higher).
#[wasm_bindgen]
pub fn needs_map(group: u32) -> Vec<u8> {
    with(|h| h.needs.map_view(group))
}

/// JSON array of every creature: {x, y, size, c (hex), a (action id), dead, sel}. Metres.
#[wasm_bindgen]
pub fn needs_creatures() -> String {
    with(|h| h.needs.creatures().to_string())
}

/// JSON of the selected creature (stats, decision, score table, action strip), or null.
#[wasm_bindgen]
pub fn needs_selected() -> String {
    with(|h| h.needs.selected().to_string())
}

/// Actions tab. Own count and seed; the top bar's N is for the other tabs.
#[wasm_bindgen]
pub fn actions_respawn(n: u32, seed: u64) {
    with(|h| h.actions.respawn(n, seed));
}

/// Left click: the creature nearest to (x, y) metres is selected.
#[wasm_bindgen]
pub fn actions_select(x: f32, y: f32) {
    with(|h| h.actions.select(x, y));
}

/// Right click: clears the selection and releases a manually ordered creature.
#[wasm_bindgen]
pub fn actions_deselect() {
    with(|h| h.actions.deselect());
}

/// Manual order for the selected creature at (x, y) metres. mode: "push", "force" or "cancel".
#[wasm_bindgen]
pub fn actions_manual(action: u32, x: f32, y: f32, mode: &str) {
    with(|h| h.actions.manual(action, x, y, mode));
}

/// Shift click: a food dot at (x, y) metres.
#[wasm_bindgen]
pub fn actions_drop_food(x: f32, y: f32) {
    with(|h| h.actions.drop_food(x, y));
}

/// Queue threshold (1 to 4), interrupt chance per sim s, bite power scale, bite interval (s),
/// food dots per sim s, and food nutrition.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn actions_set_config(queue_below: u32, interrupt: f32, power: f32, bite_interval: f32, food_rate: f32, food_nutrition: f32) {
    with(|h| h.actions.set_config(queue_below, interrupt, power, bite_interval, food_rate, food_nutrition));
}

/// Level picker: that LOD level (0 coarsest ..= 3 finest) is the finest everywhere on the map.
#[wasm_bindgen]
pub fn actions_set_level(level: u32) {
    with(|h| h.actions.set_level(level));
}

/// Fading trail of the bite map on or off.
#[wasm_bindgen]
pub fn actions_set_trail(on: bool) {
    with(|h| h.actions.set_trail(on));
}

/// JSON of one cell (hover): level, bite hurt and want, food, colour buckets. layer: 0 Ground, 1 Crowd. Null outside the map.
#[wasm_bindgen]
pub fn actions_inspect(x: u32, y: u32, layer: u32) -> String {
    with(|h| h.actions.inspect(x, y, layer).to_string())
}

/// RGBA bytes, 256 x 160: the entities. mode: "species" or "action".
#[wasm_bindgen]
pub fn actions_entities(mode: &str) -> Vec<u8> {
    with(|h| h.actions.entities_view(mode))
}

/// RGBA bytes, 256 x 160: one map. view: 1 food, 2 bite hurt, 3 bite want, 4 colour; layer: 0 Ground, 1 Crowd.
#[wasm_bindgen]
pub fn actions_map(view: u32, layer: u32) -> Vec<u8> {
    with(|h| h.actions.map_view(view, layer))
}

/// JSON array of every creature: {x, y, size, c (hex), a (action id or -1), dead, sel}. Metres.
#[wasm_bindgen]
pub fn actions_creatures() -> String {
    with(|h| h.actions.creatures().to_string())
}

/// JSON of the selected creature (stats, chain, path, strip), or null.
#[wasm_bindgen]
pub fn actions_selected() -> String {
    with(|h| h.actions.selected().to_string())
}

/// DNA tab. Own count and seed; the top bar's N is for the other tabs.
#[wasm_bindgen]
pub fn dna_respawn(n: u32, seed: u64) {
    with(|h| h.dna.respawn(n, seed));
}

/// Left click: the creature nearest to (x, y) metres is selected.
#[wasm_bindgen]
pub fn dna_select(x: f32, y: f32) {
    with(|h| h.dna.select(x, y));
}

/// Right click: clears the selection.
#[wasm_bindgen]
pub fn dna_deselect() {
    with(|h| h.dna.deselect());
}

/// Every male's Social up to at least 95, so they socialise and spray.
#[wasm_bindgen]
pub fn dna_force_socialize() {
    with(|h| h.dna.force_socialize());
}

/// Shift click: the selected male's (or the nearest male's) DNA sprayed as a sample at (x, y) metres.
#[wasm_bindgen]
pub fn dna_drop_sample(x: f32, y: f32) {
    with(|h| h.dna.drop_sample(x, y));
}

/// Overrides: match_min, anomaly_chance, anomaly_scale, new_species_chance (negative: the DNA's own value),
/// and age_speed (sim-seconds of ageing per sim second).
#[wasm_bindgen]
pub fn dna_set_overrides(match_min: f32, anomaly_chance: f32, anomaly_scale: f32, new_species_chance: f32, age_speed: f32) {
    with(|h| h.dna.set_overrides(match_min, anomaly_chance, anomaly_scale, new_species_chance, age_speed));
}

/// RGBA bytes of the DNA map, 256 x 160. mode: 0 father, 1 value, 2 none. layer: 0 Ground, 1 Crowd.
#[wasm_bindgen]
pub fn dna_view(mode: u32, layer: u32) -> Vec<u8> {
    with(|h| h.dna.view(mode, layer))
}

/// JSON array of every creature: {x, y, size, c (hex), sex, preg, sel, ring}. Metres.
#[wasm_bindgen]
pub fn dna_creatures() -> String {
    with(|h| h.dna.creatures().to_string())
}

/// JSON of the selected creature (species, sex, age, aged values against the base, DNA id, chains), or null.
#[wasm_bindgen]
pub fn dna_selected() -> String {
    with(|h| h.dna.selected().to_string())
}

/// Hover: JSON of the cell's level and the samples in its texel (DNA id, species, share, seconds left, state).
#[wasm_bindgen]
pub fn dna_inspect(x: u32, y: u32, layer: u32) -> String {
    with(|h| h.dna.inspect(x, y, layer).to_string())
}

/// The level picker: 0 (coarsest) to 3 (finest).
#[wasm_bindgen]
pub fn dna_set_level(level: u32) {
    with(|h| h.dna.set_level(level));
}

/// Remove DNA: despawns only the selected creature's DNA.
#[wasm_bindgen]
pub fn dna_remove_dna() {
    with(|h| h.dna.remove_dna());
}

/// Kill: despawns the selected creature with its DNA.
#[wasm_bindgen]
pub fn dna_kill() {
    with(|h| h.dna.kill());
}

/// The random DNA delete timer: on or off, and its interval in sim seconds (1 to 60).
#[wasm_bindgen]
pub fn dna_set_timer(on: bool, seconds: f32) {
    with(|h| h.dna.set_timer(on, seconds));
}

/// The DNA check's interval in ticks (30 to 600).
#[wasm_bindgen]
pub fn dna_set_check(ticks: u32) {
    with(|h| h.dna.set_check(ticks));
}

fn main() {}

/// Grass tab: the config as JSON (see grass_host::GrassConfig). Returns "" on success, else the error text.
#[wasm_bindgen]
pub fn grass_reset(config: &str) -> String {
    with(|h| match grass_host::parse_config(config).and_then(|c| h.grass.reset(c)) {
        Ok(()) => String::new(),
        Err(e) => e,
    })
}

/// Grass tab: the defaults of every setting, as JSON. The page builds its number boxes from it.
#[wasm_bindgen]
pub fn grass_defaults() -> String {
    grass_host::defaults_json()
}

/// Grass tab: RGBA bytes, 256 x 160. view: 0 LowerGrass, 1 HigherGrass, 2 seen Lower, 3 seen Higher, 4 plants.
#[wasm_bindgen]
pub fn grass_view(view: u32) -> Vec<u8> {
    with(|h| h.grass.view(view))
}

/// AI tab: the full loop (needs, actions and need_based_ai). Its own N and seed through ai_respawn.
#[wasm_bindgen]
pub fn ai_respawn(n: u32, seed: u64) {
    with(|h| h.ai.respawn(n, seed));
}

#[wasm_bindgen]
pub fn ai_select(x: f32, y: f32) {
    with(|h| h.ai.select(x, y));
}

#[wasm_bindgen]
pub fn ai_deselect() {
    with(|h| h.ai.deselect());
}

/// mode: push | force | cancel, for the selected creature.
#[wasm_bindgen]
pub fn ai_manual(action: u32, x: f32, y: f32, mode: &str) {
    with(|h| h.ai.manual(action, x, y, mode));
}

#[wasm_bindgen]
pub fn ai_drop_food(x: f32, y: f32) {
    with(|h| h.ai.drop_food(x, y));
}

/// The page's sliders: cancel margin, action timeout, track radius, needs every, idle threshold, food rate.
#[wasm_bindgen]
pub fn ai_set_config(margin: f32, timeout: f32, track: f32, every: u32, idle: f32, food: f32) {
    with(|h| h.ai.set_config(margin, timeout, track, every, idle, food));
}

#[wasm_bindgen]
pub fn ai_set_per_creature(on: bool) {
    with(|h| h.ai.set_per_creature(on));
}

/// view: species | action.
#[wasm_bindgen]
pub fn ai_view(mode: &str) -> Vec<u8> {
    with(|h| h.ai.view(mode))
}

#[wasm_bindgen]
pub fn ai_selected() -> String {
    with(|h| h.ai.selected().to_string())
}

/// LOD tab. Rebuilds the dots: n dots, seed (the world is fixed at 4096 cells).
#[wasm_bindgen]
pub fn lod_reset(n: u32, seed: u64) {
    with(|h| h.lod.respawn(n.clamp(1, 20000), seed));
}

/// Viewport centre in cells and zoom (0.25 to 16).
#[wasm_bindgen]
pub fn lod_set_viewport(cx: f32, cy: f32, zoom: f32) {
    with(|h| h.lod.set_viewport(cx, cy, zoom));
}

/// Applies LodConfig JSON. Returns "" or the error text.
#[wasm_bindgen]
pub fn lod_apply(text: &str) -> String {
    with(|h| match lod_config_text(text).and_then(|c: LodConfig| h.lod.apply(c)) {
        Ok(()) => String::new(),
        Err(e) => e,
    })
}

/// The current LodConfig as JSON (the defaults before any Apply).
#[wasm_bindgen]
pub fn lod_config() -> String {
    with(|h| h.lod.config_json().to_string())
}

/// World view JSON: windows, viewport, dots, exposures of the last 0.5 s.
#[wasm_bindgen]
pub fn lod_world() -> String {
    with(|h| h.lod.world_json().to_string())
}

/// Metrics JSON: per level bytes and windows, totals, dropped, generation, exposures in view.
#[wasm_bindgen]
pub fn lod_metrics() -> String {
    with(|h| h.lod.metrics_json().to_string())
}

/// One level's texture as 512 x 512 RGBA.
#[wasm_bindgen]
pub fn lod_hue(lvl: u32) -> Vec<u8> {
    with(|h| h.lod.hue_view(lvl))
}

/// The texel under hue-view pixel (px, py) of level lvl, JSON.
#[wasm_bindgen]
pub fn lod_inspect(lvl: u32, px: f32, py: f32) -> String {
    with(|h| h.lod.inspect(lvl, px, py).to_string())
}

/// Every moving body of one layer, flattened as x, y (cells), rot, size (cells), for the arrows.
#[wasm_bindgen]
pub fn physics_bodies(opt: u32) -> Vec<f32> {
    with(|h| h.physics.bodies(opt))
}

/// The selected creature's near-scan texels, each with its level and per-target weights (JSON).
#[wasm_bindgen]
pub fn vision_texels() -> String {
    with(|h| h.vision.texels().to_string())
}

/// Selects the next creature with long-range vision.
#[wasm_bindgen]
pub fn vision_select_long() {
    with(|h| h.vision.select_long());
}

/// The long-range demo: coarse candidates and the refined hit of the selected creature (JSON).
#[wasm_bindgen]
pub fn vision_long() -> String {
    with(|h| h.vision.long().to_string())
}

/// The selected creature's comfort rect and the texels under it, each with its level (JSON).
#[wasm_bindgen]
pub fn stats_comfort() -> String {
    with(|h| h.stats.comfort().to_string())
}

/// Creatures tab: orders the action towards the target after rebuilding the scene (Run action).
#[wasm_bindgen]
pub fn creatures_run() {
    with(|h| h.creatures.run());
}

/// Creature (one of the five names) and sex ("female" or "male"). Resets the scene; another creature gets the action's
/// default target and distance. Returns JSON {target, distance}.
#[wasm_bindgen]
pub fn creatures_set_creature(name: &str, sex: &str) -> String {
    with(|h| h.creatures.set_creature(name, sex).to_string())
}

/// Action id (0 to 8). Sets its default target and distance and resets the scene. Returns JSON {target, distance}.
#[wasm_bindgen]
pub fn creatures_set_action(action: u32) -> String {
    with(|h| h.creatures.set_action(action).to_string())
}

/// Target by name (minnow, carp, pike, snail, crayfish, algae, corpse, poop or point). Resets the scene.
#[wasm_bindgen]
pub fn creatures_set_target(name: &str) {
    with(|h| h.creatures.set_target(name));
}

/// Edge-to-edge distance in metres (0.2 to 6). Resets the scene.
#[wasm_bindgen]
pub fn creatures_set_distance(metres: f32) {
    with(|h| h.creatures.set_distance(metres));
}

/// LOD of the page's sprites: 3 finest (32 px) .. 0 coarsest (4 px). Drawing only.
#[wasm_bindgen]
pub fn creatures_set_lod(level: u32) {
    with(|h| h.creatures.set_lod(level));
}

/// The five types as JSON: name, title, description, sprite variants, and the action ids each uses.
#[wasm_bindgen]
pub fn creatures_types() -> String {
    with(|h| h.creatures.types_json().to_string())
}

/// The scene as JSON: creature, target body or point, rings, result line, distance, sim time.
#[wasm_bindgen]
pub fn creatures_scene() -> String {
    with(|h| h.creatures.scene().to_string())
}

/// RGBA bytes of a creature's sprite at a LOD level (3 to 0), multiplied by the colour (r, g, b). Side = sqrt(len / 4).
#[wasm_bindgen]
pub fn creatures_sprite(name: &str, lod: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
    CreaturesHost::sprite_pixels(name, lod, (r, g, b))
}
