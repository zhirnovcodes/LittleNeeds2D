//! Grass tests G1 to G4. They check guarantees only: settings errors, the aging formula, placement rules and the
//! waving mask. Nothing here asserts balance or how fast the pond greens.

use bevy_ecs::entity::Entity;
use bevy_ecs::schedule::{IntoScheduleConfigs, Schedule};
use bevy_ecs::world::World;
use ln_core::{texel_centre, IVec2, Layer, Render, RngSeeder, SimRng, Transform2, Vec2};
use bevy_ecs::message::Messages;
use lod::{ChunksExposed, LodSettings, LodState, Viewport};
use ln_core::Lod;
use maps::{
    color_add_system, cover_hit, grass_pass_system, maps_ensure_system, rock_pass_system, static_index_system, static_raster_system,
    ColorMap, ComfortMap, DensityMap, FillMode, GrassHide, MapStatic, MapsMetrics, NutritionMap, Presence32, PushOutMap, StaticBase,
    StaticIndex, TexelCover, WorldSize,
};
use sim::grass::{grass_age, grass_bundle, grass_extras, grass_seed, grass_wave, stage_colour, Grass, GrassKind, GrassMetrics, GrassSettings};
use sim::scenario::{apply_overrides, load_scenario, Scenario};
use sim::tuning::GrassObj;
use std::path::PathBuf;

fn test_pond() -> Scenario {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios/test_pond.ron");
    load_scenario(&p).unwrap()
}

fn sets(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn err_of(pairs: &[(&str, &str)]) -> String {
    match apply_overrides(&test_pond(), &sets(pairs)) {
        Ok(_) => panic!("expected an error for {pairs:?}"),
        Err(e) => e.0,
    }
}

/// A world with the grass resources and the given settings. Every cadence is 1 so a schedule run is one run.
fn grass_world(ws: WorldSize, algae: GrassObj, weed: GrassObj, seed: u64) -> World {
    let mut world = World::new();
    world.insert_resource(ws);
    world.insert_resource(RngSeeder::new(seed));
    world.insert_resource(GrassSettings { kinds: [algae, weed], age_every: 150, seed_every: 300, wave_every: 8 });
    world.insert_resource(GrassMetrics::default());
    world
}

fn spawn_plant(world: &mut World, kind: GrassKind, o: &GrassObj, pos: Vec2, side: f32, age: f32) -> Entity {
    let mut e = world.spawn(grass_bundle(kind, o, pos, side, age, 7));
    grass_extras(o, side).insert_world(&mut e);
    e.id()
}

fn texel(x: i32, y: i32) -> Vec2 {
    texel_centre(IVec2::new(x, y))
}

// ---- G1 settings errors -------------------------------------------------------------------------------------------

#[test]
fn g1_size_order_names_the_field() {
    let e = err_of(&[("params.objects.algae.size", "[5.0, 2.0]")]);
    assert!(e.contains("params.objects.algae.size"), "{e}");
}

#[test]
fn g1_cover_above_one_names_the_field() {
    let e = err_of(&[("params.objects.weed.cover", "1.5")]);
    assert!(e.contains("params.objects.weed.cover"), "{e}");
}

#[test]
fn g1_negative_seed_cap_names_the_field() {
    let e = err_of(&[("params.objects.algae.seed_cap", "-0.1")]);
    assert!(e.contains("params.objects.algae.seed_cap"), "{e}");
}

#[test]
fn g1_unknown_grass_key_names_the_key() {
    let e = err_of(&[("params.objects.algae.colour_yung", "[1, 2, 3, 4]")]);
    assert!(e.contains("colour_yung"), "{e}");
}

#[test]
fn g1_removed_sim_regrow_is_an_error() {
    let e = err_of(&[("update_times.sim_regrow", "30")]);
    assert!(e.contains("sim_regrow"), "{e}");
}

// ---- G2 aging formula ---------------------------------------------------------------------------------------------

#[test]
fn g2_aging_follows_the_formulas() {
    // Runs of 150 ticks are 5 s. Height grows 1.25 per run, high_at 2.5: HigherGrass from the second run.
    let o = GrassObj {
        size: (2.0, 6.0),
        size_per_s: 0.02,
        height: (0.0, 10.0),
        height_per_s: 0.25,
        high_at: 2.5,
        max_age_s: 15.0,
        nutrition_per_texel: 0.0,
        comfort: 0.0,
        ..GrassObj::algae()
    };
    let mut world = grass_world(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), 1);
    let e = spawn_plant(&mut world, GrassKind::Algae, &o, texel(10, 10), 2.0, 0.0);
    let mut sched = Schedule::default();
    sched.add_systems(grass_age);

    for k in 1..=2 {
        sched.run(&mut world);
        let g = *world.get::<Grass>(e).expect("alive");
        assert!((g.age_s - 5.0 * k as f32).abs() < 1e-4, "age {}", g.age_s);
        assert!((g.height - (1.25 * k as f32).min(10.0)).abs() < 1e-4, "height {}", g.height);
        let t = *world.get::<Transform2>(e).unwrap();
        assert!((t.size - (2.0 + 0.02 * 5.0 * k as f32).min(6.0)).abs() < 1e-4, "side {}", t.size);
        assert_eq!(world.get::<Render>(e).unwrap().color(), stage_colour(&o, g.age_s));
        let want = if k == 1 { Layer::LowerGrass } else { Layer::HigherGrass };
        assert_eq!(t.layer, want, "layer after run {k}");
    }
    // Run 3 reaches max_age_s (15 s): the plant is despawned and counted.
    sched.run(&mut world);
    assert!(world.get::<Grass>(e).is_none(), "the plant must be despawned at max_age_s");
    assert_eq!(world.resource::<GrassMetrics>().died_old, 1);
}

#[test]
fn g2_nutrition_regrows_by_rate_and_caps_at_max() {
    let o = GrassObj { size: (2.0, 6.0), size_per_s: 0.02, max_age_s: 600.0, ..GrassObj::algae() };
    let mut world = grass_world(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), 2);
    let a = spawn_plant(&mut world, GrassKind::Algae, &o, texel(5, 5), 2.0, 0.0);
    let b = spawn_plant(&mut world, GrassKind::Algae, &o, texel(20, 20), 2.0, 0.0);
    world.get_mut::<maps::Edible>(a).unwrap().nutrition = 4.0;
    world.get_mut::<maps::Edible>(b).unwrap().nutrition = 7.99;
    let mut sched = Schedule::default();
    sched.add_systems(grass_age);
    sched.run(&mut world);

    let side = 2.0f32 + 0.02 * 5.0;
    let max = side * side * o.nutrition_per_texel;
    // a: 4 + min(regen · dt · max, max − 4).
    let want_a = 4.0 + (o.regen_per_s * 5.0 * max).min(max - 4.0);
    let got_a = world.get::<maps::Edible>(a).unwrap().nutrition;
    assert!((got_a - want_a).abs() < 1e-3, "a: {got_a} vs {want_a}");
    // b is close to max: the regrowth stops at max.
    let got_b = world.get::<maps::Edible>(b).unwrap().nutrition;
    assert!((got_b - max).abs() < 1e-3, "b: {got_b} vs max {max}");
}

// ---- G3 seed placement --------------------------------------------------------------------------------------------

fn spawn_rock(world: &mut World, x: i32, y: i32) {
    world.spawn((Transform2 { pos: texel(x, y), size: 1.0, layer: Layer::Ground, rot: 0.0 }, MapStatic));
}

/// One reproduction run for a single parent (a 1-texel algae at (32, 32), mature, chance 1) in a 64 × 64 world.
fn seed_once(seed: u64, rocks: impl Fn(&mut World), cap: f32) -> (World, Entity) {
    let o = GrassObj {
        size: (1.0, 6.0),
        seed_age_s: 0.0,
        seed_chance: 1.0,
        seed_cap: cap,
        ..GrassObj::algae()
    };
    let mut world = grass_world(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), seed);
    let parent = spawn_plant(&mut world, GrassKind::Algae, &o, texel(32, 32), 1.0, 0.0);
    rocks(&mut world);
    let mut sched = Schedule::default();
    sched.add_systems(grass_seed);
    sched.run(&mut world);
    (world, parent)
}

#[test]
fn g3_seedling_touches_the_ring_and_overlaps_nothing() {
    for seed in 0..30u64 {
        // Random rocks on about 30 % of the texels, except the parent's texel.
        let mut rng = SimRng::from_seed(seed + 100);
        let mut rock_at = Vec::new();
        for x in 0..64 {
            for y in 0..64 {
                if (x, y) != (32, 32) && rng.next_f32() < 0.3 {
                    rock_at.push((x, y));
                }
            }
        }
        let rocks = move |w: &mut World| {
            for &(x, y) in &rock_at {
                spawn_rock(w, x, y);
            }
        };
        let (mut world, _parent) = seed_once(seed, &rocks, 1.0);
        let m = world.resource::<GrassMetrics>().clone();
        assert_eq!(m.seeded + m.seed_blocked, 1, "one attempt per run");

        let mut plants: Vec<(i32, i32)> = Vec::new();
        for (_, t) in world.query::<(&Grass, &Transform2)>().iter(&world) {
            let c = ln_core::to_texel(t.pos);
            plants.push((c.x, c.y));
        }
        // Each plant is on its own texel, none on a rock; the seedling is on the parent's ring.
        let mut seen = std::collections::HashSet::new();
        for p in &plants {
            assert!(seen.insert(*p), "two plants on {p:?}");
        }
        let rock_set: std::collections::HashSet<(i32, i32)> = rock_at_set(&mut world);
        for p in &plants {
            if *p == (32, 32) {
                continue;
            }
            assert!(!rock_set.contains(p), "seedling on a rock at {p:?}");
            let d = (p.0 - 32).abs().max((p.1 - 32).abs());
            assert_eq!(d, 1, "seedling {p:?} is not on the parent's ring");
        }
    }
}

/// Rock texels: the statics that are not grass.
fn rock_at_set(world: &mut World) -> std::collections::HashSet<(i32, i32)> {
    let mut out = std::collections::HashSet::new();
    let mut q = world.query_filtered::<&Transform2, (bevy_ecs::prelude::With<MapStatic>, bevy_ecs::prelude::Without<Grass>)>();
    for t in q.iter(world) {
        let c = ln_core::to_texel(t.pos);
        out.insert((c.x, c.y));
    }
    out
}

#[test]
fn g3_a_ring_fully_blocked_spawns_nothing_and_counts_blocked() {
    let ring = |w: &mut World| {
        for dx in -1..=1 {
            for dy in -1..=1 {
                if (dx, dy) != (0, 0) {
                    spawn_rock(w, 32 + dx, 32 + dy);
                }
            }
        }
    };
    let (world, _) = seed_once(1, ring, 1.0);
    let m = world.resource::<GrassMetrics>();
    assert_eq!(m.seeded, 0);
    assert_eq!(m.seed_blocked, 1);
}

#[test]
fn g3_at_the_cap_nothing_spawns() {
    // cap × w × h = 0.0001 × 4096 = 0.41 texels, and the parent alone is 1 texel.
    let (world, _) = seed_once(2, |_: &mut World| {}, 0.0001);
    let m = world.resource::<GrassMetrics>();
    assert_eq!(m.seeded, 0);
}

// ---- G4 waving mask -----------------------------------------------------------------------------------------------

#[test]
fn g4_cover_share_extremes_and_partial_share() {
    let none = TexelCover { share: 0, seed: 5 };
    let all = TexelCover { share: 255, seed: 5 };
    let half = TexelCover { share: 128, seed: 5 };
    let half2 = TexelCover { share: 128, seed: 6 };
    let (mut n_none, mut n_all, mut n_half) = (0usize, 0usize, 0usize);
    let (mut set1, mut set2) = (Vec::new(), Vec::new());
    for x in 0..12u32 {
        for y in 0..12u32 {
            n_none += cover_hit(none, x, y) as usize;
            n_all += cover_hit(all, x, y) as usize;
            if cover_hit(half, x, y) {
                n_half += 1;
                set1.push((x, y));
            }
            if cover_hit(half2, x, y) {
                set2.push((x, y));
            }
        }
    }
    assert_eq!(n_none, 0, "share 0 paints nothing");
    assert_eq!(n_all, 144, "share 255 paints every texel");
    assert!((29..=115).contains(&n_half), "share 128 paints {n_half} of 144 texels, outside 20 to 80 %");
    assert_ne!(set1, set2, "a new seed must change the painted set");
}

#[test]
fn g4_a_wave_repaints_colour_only() {
    let ws = WorldSize { w: 64, h: 64 };
    let weed = GrassObj {
        size: (12.0, 12.0),
        size_per_s: 0.0,
        cover: 0.5,
        height: (0.0, 0.0),
        ..GrassObj::weed()
    };
    let mut world = grass_world(ws, GrassObj::algae(), weed.clone(), 3);
    // LOD off: level 3 is the whole map. The colour passes need their resources, as MapsPlugin would insert them.
    let st = LodState::build(&LodSettings::default(), ws, &Viewport::default());
    world.insert_resource(ColorMap::new(&st));
    world.insert_resource(ComfortMap::new(&st));
    world.insert_resource(NutritionMap::new(&st));
    world.insert_resource(DensityMap::new(&st));
    world.insert_resource(PushOutMap::new(&st));
    world.insert_resource(StaticBase::new(&st));
    world.init_resource::<maps::RasterJobs>();
    world.insert_resource(StaticIndex::new(ws, 8));
    world.insert_resource(maps::RockBits::new(ws));
    world.insert_resource(maps::RockColour::default());
    world.insert_resource(GrassHide(0.7));
    world.insert_resource(FillMode::default());
    world.insert_resource(st);
    world.init_resource::<MapsMetrics>();
    world.init_resource::<Messages<ChunksExposed>>();
    spawn_plant(&mut world, GrassKind::Weed, &weed, texel(20, 20), 12.0, 0.0);

    // Grass is never baked: the colour passes paint it every run, and a wave only changes its cover.
    let mut colour = Schedule::default();
    colour.add_systems(
        (maps_ensure_system, static_index_system, maps::rock_bits_system, static_raster_system, color_add_system, grass_pass_system, rock_pass_system).chain(),
    );
    colour.run(&mut world);
    let mut wave = Schedule::default();
    wave.add_systems(grass_wave);

    let snapshot = |w: &World| -> Vec<Presence32> { w.resource::<ColorMap>().layers[0].level(Lod::L3).to_vec() };
    let before = snapshot(&world);

    wave.run(&mut world);
    colour.run(&mut world);

    assert_ne!(before, snapshot(&world), "a wave must change the painted colour");
    assert_eq!(world.resource::<GrassMetrics>().waves, 1);
}
