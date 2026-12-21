//! World generation: rocks (some two layers high), algae and weed scattered by spread and size. Uniform random placement, overlap allowed,
//! items added until the sum of size² reaches spread × w × h. Grass goes only where the soil lets it grow. Grass starts at a random age in [0, max_age_s / 2].
//! Driven by the god seed, single-threaded.

use bevy_ecs::world::World;
use ln_core::{to_texel, IVec2, Layer, Render, SimRng, Transform2, Vec2};
use maps::{BlobShape, CollisionMask, MapStatic, WorldSize};
use physics::RigidBody;

use crate::grass::{grass_bundle, grass_extras, GrassKind};
use crate::lifecycle::Rock;
use crate::scenario::{Scatter, Scenario, SimError};
use crate::soil::Soil;
use crate::tuning::Objects;

const WORLD_SALT: u64 = 0x0057_0B1D;

/// Positions (metres) and sides (texels) of one kind of object until the covered area reaches `spread`. Only cells that
/// `ok` accepts are used; the covered area stays the same, so the rest of the world gets denser.
pub fn scatter(w: u32, h: u32, sc: &Scatter, rng: &mut SimRng, ok: impl Fn(IVec2) -> bool) -> Vec<(Vec2, f32)> {
    let target = sc.spread as f64 * w as f64 * h as f64;
    let (wm, hm) = (w as f32 / 10.0, h as f32 / 10.0);
    let (lo, hi) = sc.size;
    let mut sum = 0.0f64;
    let mut out = Vec::new();
    // A small world can be bare all over (the bare share is of the whole noise, sampled): give up instead of hanging.
    let mut misses = 0;
    while sum < target && misses < 10_000 {
        let size = rng.range_f32(lo, hi).clamp(lo, hi);
        let pos = Vec2::new(rng.range_f32(0.0, wm), rng.range_f32(0.0, hm));
        if !ok(to_texel(pos)) {
            misses += 1;
            continue;
        }
        misses = 0;
        sum += (size as f64) * (size as f64);
        out.push((pos, size));
    }
    out
}

/// Rocks, algae and weed for the scenario's world, from the god seed.
pub fn spawn_world(world: &mut World, s: &Scenario) -> Result<(), SimError> {
    let mut rng = SimRng::from_seed(s.seed() ^ WORLD_SALT);
    let (w, h) = (s.world.w, s.world.h);
    let objects: Objects = s.params.objects.clone();
    let soil = Soil::new(&s.world.soil, WorldSize { w, h }, s.seed());
    world.insert_resource(soil);

    // A low rock is one Ground static. A tall rock adds the same rock (same outline) on Crowd: each copy blocks its own
    // collision layer and is painted in its own layer's colour map and picture.
    let rough = (objects.rock.roughness.clamp(0.0, 1.0) * 255.0).round() as u8;
    for (pos, size) in scatter(w, h, &s.world.rocks, &mut rng, |_| true) {
        let shape = BlobShape { seed: rng.next_u32(), rough };
        let tall = rng.next_f32() < objects.rock.tall_share;
        let layers: &[(Layer, CollisionMask)] =
            if tall { &[(Layer::Ground, CollisionMask::GROUND), (Layer::Crowd, CollisionMask::CROWD)] } else { &[(Layer::Ground, CollisionMask::GROUND)] };
        for &(layer, mask) in layers {
            world.spawn((
                Transform2 { pos, size, layer, rot: 0.0 },
                Render::new(objects.rock.colour),
                RigidBody { density: objects.rock.density, layers: mask },
                MapStatic,
                Rock,
                shape,
            ));
        }
    }
    for (kind, sc, o) in [
        (GrassKind::Algae, &s.world.algae, &objects.algae),
        (GrassKind::Weed, &s.world.weed, &objects.weed),
    ] {
        for (pos, size) in scatter(w, h, sc, &mut rng, |c| soil.grows(c)) {
            let side = size.clamp(o.size.0, o.size.1);
            let age = rng.range_f32(0.0, o.max_age_s * 0.5);
            let seed = rng.next_u32();
            let mut e = world.spawn(grass_bundle(kind, o, pos, side, age, seed));
            grass_extras(o, side).insert_world(&mut e);
        }
    }
    Ok(())
}
