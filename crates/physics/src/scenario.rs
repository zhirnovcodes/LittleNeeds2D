//! Body builders shared by the tests, the example and the testbed presets. Not part of the simulation.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::World;
use ln_core::{Layer, Render, Rgba8, SimRng, Transform2, Vec2};
use maps::{CollisionMask, MapStatic, WorldSize};

use crate::components::{Dynamic, MoveIntent, RigidBody};

/// Rock density in the random world and the rock wall.
pub const ROCK_DENSITY: f32 = 50.0;

/// A moving body with a colour. Fills its own group's layer.
#[allow(clippy::too_many_arguments)]
pub fn spawn_body(
    world: &mut World,
    pos: Vec2,
    size: f32,
    layer: Layer,
    density: f32,
    inertia: f32,
    friction: f32,
    velocity: Vec2,
    colour: Rgba8,
) -> Entity {
    world
        .spawn((
            Transform2 { pos, size, layer, rot: 0.0 },
            Render::new(colour),
            RigidBody::on(density, layer.group()),
            Dynamic { inertia, velocity, friction },
        ))
        .id()
}

/// A static rock of density 50 that fills `layers`: GROUND for a small rock, BOTH for a high rock.
pub fn spawn_rock(world: &mut World, pos: Vec2, size: f32, layers: CollisionMask) -> Entity {
    world
        .spawn((
            Transform2 { pos, size, layer: Layer::Ground, rot: 0.0 },
            Render::new(Rgba8::rgb(90, 90, 96)),
            RigidBody { density: ROCK_DENSITY, layers },
            MapStatic,
        ))
        .id()
}

fn random_colour(rng: &mut SimRng) -> Rgba8 {
    Rgba8::rgb(
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
        rng.range_u32(40, 256) as u8,
    )
}

/// Testbed "Random" and the P6/P7 world: n bodies (random colour, Ground or Crowd, size 0.5 to 6 texels,
/// density 0.5 to 3, inertia 0.5 to 3, friction 0.5 to 3, velocity up to 1 m/s) plus 6 rocks (size 10 to 24),
/// alternately small (GROUND) and high (BOTH).
pub fn spawn_random(world: &mut World, ws: WorldSize, n: u32, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    for _ in 0..n {
        let colour = random_colour(&mut rng);
        let layer = if rng.next_f32() < 0.5 { Layer::Ground } else { Layer::Crowd };
        let size = rng.range_f32(0.5, 6.0);
        let density = rng.range_f32(0.5, 3.0);
        let inertia = rng.range_f32(0.5, 3.0);
        let friction = rng.range_f32(0.5, 3.0);
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let v = Vec2::from_angle(rng.range_f32(0.0, std::f32::consts::TAU)) * rng.range_f32(0.0, 1.0);
        spawn_body(world, pos, size, layer, density, inertia, friction, v, colour);
    }
    for i in 0..6 {
        let size = rng.range_f32(10.0, 24.0);
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        let layers = if i % 2 == 0 { CollisionMask::GROUND } else { CollisionMask::BOTH };
        spawn_rock(world, pos, size, layers);
    }
}

/// P1 and the "Pile-up" preset: n bodies of size 1, density 1, inertia 1, friction 2, all on one texel's centre.
pub fn spawn_pile(world: &mut World, pos: Vec2, n: u32) {
    for _ in 0..n {
        spawn_body(world, pos, 1.0, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, Rgba8::rgb(230, 140, 40));
    }
}

/// "Rock wall" preset: 8 small rocks (GROUND) in a column at x = 12 m (size 20, touching), and 50 walkers on
/// the left (Ground) with a MoveIntent through the wall at 1 m/s.
pub fn spawn_rock_wall(world: &mut World, seed: u64) {
    let mut rng = SimRng::from_seed(seed);
    for i in 0..8 {
        spawn_rock(world, Vec2::new(12.0, 1.0 + 2.0 * i as f32), 20.0, CollisionMask::GROUND);
    }
    for _ in 0..50 {
        let y = rng.range_f32(1.0, 15.0);
        let pos = Vec2::new(rng.range_f32(1.0, 6.0), y);
        let e = spawn_body(world, pos, 1.5, Layer::Ground, 1.0, 1.0, 2.0, Vec2::ZERO, random_colour(&mut rng));
        world.entity_mut(e).insert(MoveIntent { target: Vec2::new(22.0, y), speed: 1.0 });
    }
}
