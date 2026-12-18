//! Test world builder and host drift. Compiled only with the `testkit` feature.

use bevy_ecs::component::Component;
use bevy_ecs::prelude::{Local, Query, Res, Without, World};
use ln_core::{Layer, Render, Rgba8, SimRng, SimTick, Transform2, Vec2, DT};

use crate::comfort::ComfortSource;
use crate::grid::WorldSize;
use crate::statics::MapStatic;

/// Host-only drift velocity in metres per second.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct Velocity(pub Vec2);

/// Spawns `n` random entities plus 3 oversize ones (20 to 40 texels), drawn from one seeded generator.
/// Layers: 40 % Ground, 35 % Crowd, 15 % LowerGrass, 10 % HigherGrass. Sizes 0.25 to 6 texels.
/// ComfortSource on about 30 %, MapStatic on about 5 %.
pub fn spawn_random(world: &mut World, ws: WorldSize, n: u32, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for i in 0..n + 3 {
        let rgb = Rgba8::rgb(
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
        );
        let r = rng.next_f32();
        let layer = if r < 0.40 {
            Layer::Ground
        } else if r < 0.75 {
            Layer::Crowd
        } else if r < 0.90 {
            Layer::LowerGrass
        } else {
            Layer::HigherGrass
        };
        let size = if i < n {
            rng.range_f32(0.25, 6.0)
        } else {
            rng.range_f32(20.0, 40.0)
        };
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let comfort = rng.next_f32() < 0.30;
        let comfort_value = rng.range_f32(-1.0, 1.0);
        let is_static = i < n && rng.next_f32() < 0.05;

        let mut e = world.spawn((
            Transform2 { pos, size, layer, rot: 0.0 },
            Render::new(rgb),
            Velocity::default(),
        ));
        if comfort {
            e.insert(ComfortSource::new(comfort_value));
        }
        if is_static {
            e.insert(MapStatic);
        }
    }
}

/// Moves every non-static entity at its velocity (fixed 1/30 s steps). Velocities are re-picked
/// (0 to 1 m/s) every 60 ticks and bodies bounce off the world edges.
pub fn drift_system(
    ws: Res<WorldSize>,
    tick: Res<SimTick>,
    mut rng: Local<SimRng>,
    mut q: Query<(&mut Transform2, &mut Velocity), Without<MapStatic>>,
) {
    let repick = tick.0 % 60 == 0;
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for (mut t, mut v) in &mut q {
        if repick {
            let speed = rng.range_f32(0.0, 1.0);
            let angle = rng.range_f32(0.0, std::f32::consts::TAU);
            v.0 = Vec2::from_angle(angle) * speed;
        }
        t.pos += v.0 * DT;
        if t.pos.x < 0.0 {
            t.pos.x = -t.pos.x;
            v.0.x = v.0.x.abs();
        } else if t.pos.x > wm {
            t.pos.x = 2.0 * wm - t.pos.x;
            v.0.x = -v.0.x.abs();
        }
        if t.pos.y < 0.0 {
            t.pos.y = -t.pos.y;
            v.0.y = v.0.y.abs();
        } else if t.pos.y > hm {
            t.pos.y = 2.0 * hm - t.pos.y;
            v.0.y = -v.0.y.abs();
        }
    }
}
