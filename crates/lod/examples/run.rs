//! cargo run -p lod --example run [--world 4096] [--zoom 8]
//! Moves the camera along a fixed path with LOD on and prints one JSON object. JSON only.

use std::time::Duration;

use bevy_app::{App, Last};
use bevy_ecs::message::MessageReader;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::{Res, ResMut};
use bevy_math::Vec2;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodPlugin, LodSettings, LodState, LodTex, ChunksExposed, Viewport};
use ln_core::{CorePlugin, Lod, WorldSize};
use serde_json::json;

/// One tick per app.update(): 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;
const TICKS: u32 = 120;
const SAMPLES: u32 = 1000;

#[derive(Resource)]
struct Tex(LodTex<f32>);

#[derive(Resource, Default)]
struct Metrics {
    messages: u64,
    chunks: u64,
    reallocations: u64,
}

/// Counts exposures and reallocations after each update.
fn collect(mut reader: MessageReader<ChunksExposed>, mut m: ResMut<Metrics>, state: Res<LodState>, mut tex: ResMut<Tex>) {
    let chunk = state.chunk as u64;
    for e in reader.read() {
        m.messages += 1;
        let w = (e.rect.w().max(0) as u64) / chunk;
        let h = (e.rect.h().max(0) as u64) / chunk;
        m.chunks += w * h;
    }
    if tex.0.ensure(&state) {
        m.reallocations += 1;
    }
}

fn arg(name: &str, default: f32) -> f32 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn main() {
    let world = arg("--world", 4096.0) as u32;
    let zoom = arg("--zoom", 8.0);
    let ws = WorldSize { w: world, h: world };
    let settings = LodSettings {
        enabled: true,
        ..LodSettings::default()
    };

    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .insert_resource(ws)
        .add_plugins(LodPlugin { settings })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)))
        .init_resource::<Metrics>()
        .add_systems(Last, collect);
    // Sizes depend only on the settings and the world, so the texture can exist before the first update.
    let sizes = LodState::build(&LodSettings { enabled: true, ..LodSettings::default() }, ws, &Viewport::default());
    app.insert_resource(Tex(LodTex::new(&sizes, 0.0f32)));
    app.update();

    let world_f = world as f32 / 10.0;
    for i in 0..TICKS {
        // Zoom changes at ticks 40 and 80; the centre walks across the middle of the world.
        let z = if (40..80).contains(&i) { 4.0 } else { zoom };
        let t = i as f32 / TICKS as f32;
        let centre = Vec2::new(world_f * (0.25 + 0.5 * t), world_f * 0.5);
        app.insert_resource(Viewport {
            centre,
            size_m: Vec2::new(192.0, 108.0) * 8.0 / z / 10.0,
            zoom: z,
        });
        app.update();
    }

    let st = app.world().resource::<LodState>().clone();
    let m = app.world().resource::<Metrics>();
    let mut levels = Vec::new();
    for lod in Lod::ALL {
        let w = &st.levels[lod.0 as usize];
        let tx = st.texels(lod);
        let cells = w.size_chunks * st.chunk;
        levels.push(json!({
            "lod": lod.0,
            "active": w.active,
            "window_cells": [cells.x, cells.y],
            "texels": [tx.x, tx.y],
            "bytes_f32": tx.x as u64 * tx.y as u64 * 4,
        }));
    }

    let mut high = [0u32; 4];
    let mut low = [0u32; 4];
    let world_cells = world as i32;
    for i in 0..SAMPLES as i32 {
        let x = (i * 7919).rem_euclid(world_cells);
        let y = (i * 104_729).rem_euclid(world_cells);
        let c = bevy_math::IVec2::new(x, y);
        high[st.hi_at(c).0 as usize] += 1;
        low[st.resolve(1, c).0 as usize] += 1;
    }

    let out = json!({
        "world": [world, world],
        "zoom": zoom,
        "levels": levels,
        "full_res_bytes_f32": world as u64 * world as u64 * 4,
        "exposed_messages": m.messages,
        "exposed_chunks": m.chunks,
        "reallocations": m.reallocations,
        "finest_levels": high,
        "local1_levels": low,
        "samples": SAMPLES,
        "screen_px": [1920, 1080],
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
