//! Grass tests G1 to G4. They check guarantees only: settings errors, the aging formula, placement rules and the
//! waving mask. Nothing here asserts balance or how fast the pond greens.

use bevy_app::{App, FixedFirst, FixedUpdate, Startup};
use bevy_ecs::entity::Entity;
use bevy_ecs::world::World;
use bevy_time::TimePlugin;
use ln_core::{texel_centre, CorePlugin, IVec2, Layer, Lod, Render, SimRng, Transform2, Vec2};
use maps::{cover_hit, ColorMap, MapStatic, MapsPlugin, Presence32, StillIndex, TexelCover, WorldSize};
use sim::grass::{chunks_now, grass_bundle, grass_extras, stage_colour, Grass, GrassKind, GrassTop, GrassTopRef, GrassMetrics, GrassPlugin};
use sim::scenario::{apply_overrides, load_scenario, Scatter, Scenario, SoilCfg};
use sim::soil::Soil;
use sim::tuning::GrassObj;
use sim::world_gen::scatter;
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

/// The maps and the grass systems, with no other crate. `every` = (age, seed, wave) in ticks; 1 means every tick.
fn grass_app(ws: WorldSize, algae: GrassObj, weed: GrassObj, seed: u64, every: (u32, u32, u32)) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .add_plugins(MapsPlugin { size: ws, ..MapsPlugin::default() })
        .add_plugins(GrassPlugin { kinds: [algae, weed], every });
    app.world_mut().run_schedule(Startup);
    app
}

/// Runs n ticks.
fn ticks(app: &mut App, n: u32) {
    for _ in 0..n {
        app.world_mut().run_schedule(FixedFirst);
        app.world_mut().run_schedule(FixedUpdate);
    }
}

/// A period longer than any test: the system never has its turn again.
const NEVER: u32 = 1_000_000;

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
    // Every tick is one run of 1/30 s. Height grows 0.5 per run, high_at 0.75: tall from the second run. A tall plant stays
    // on LowerGrass and gets a top on HigherGrass with its size and colour; the top goes with the plant.
    let dt = 1.0f32 / 30.0;
    let o = GrassObj {
        size: (2.0, 6.0),
        size_per_s: 3.0,
        height: (0.0, 10.0),
        height_per_s: 15.0,
        high_at: 0.75,
        max_age_s: 2.5 * dt,
        nutrition_per_texel: 0.0,
        comfort: 0.0,
        ..GrassObj::algae()
    };
    let mut app = grass_app(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), 1, (1, NEVER, NEVER));
    let e = spawn_plant(app.world_mut(), GrassKind::Algae, &o, texel(10, 10), 2.0, 0.0);
    for k in 1..=2 {
        ticks(&mut app, 1);
        let g = *app.world().get::<Grass>(e).expect("alive");
        assert!((g.age_s - dt * k as f32).abs() < 1e-4, "age {}", g.age_s);
        assert!((g.height - 0.5 * k as f32).abs() < 1e-4, "height {}", g.height);
        let t = *app.world().get::<Transform2>(e).unwrap();
        assert!((t.size - (2.0 + 0.1 * k as f32)).abs() < 1e-4, "side {}", t.size);
        assert_eq!(app.world().get::<Render>(e).unwrap().color(), stage_colour(&o, g.age_s));
        assert_eq!(t.layer, Layer::LowerGrass, "the plant stays on the ground, run {k}");
        let top = app.world().get::<GrassTopRef>(e).map(|r| r.0);
        if k == 1 {
            assert!(top.is_none(), "not tall yet");
        } else {
            let top = top.expect("a tall plant has a top");
            let tt = *app.world().get::<Transform2>(top).unwrap();
            assert_eq!((tt.pos, tt.size, tt.layer), (t.pos, t.size, Layer::HigherGrass));
            assert_eq!(app.world().get::<Render>(top).unwrap().color(), stage_colour(&o, g.age_s));
            assert!(app.world().get::<GrassTop>(top).is_some());
        }
    }
    let top = app.world().get::<GrassTopRef>(e).unwrap().0;
    // Run 3 passes max_age_s: the plant is despawned, and counted as old, not as eaten.
    ticks(&mut app, 1);
    assert!(app.world().get::<Grass>(e).is_none(), "the plant must be despawned at max_age_s");
    assert!(app.world().get_entity(top).is_err(), "its top goes with it");
    let m = app.world().resource::<GrassMetrics>();
    assert_eq!((m.died_old, m.eaten), (1, 0));
}

#[test]
fn g2_nutrition_regrows_by_rate_and_caps_at_max() {
    let o = GrassObj { size: (2.0, 6.0), size_per_s: 0.0, regen_per_s: 3.0, max_age_s: 600.0, ..GrassObj::algae() };
    let mut app = grass_app(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), 2, (1, NEVER, NEVER));
    let a = spawn_plant(app.world_mut(), GrassKind::Algae, &o, texel(5, 5), 2.0, 0.0);
    let b = spawn_plant(app.world_mut(), GrassKind::Algae, &o, texel(20, 20), 2.0, 0.0);
    app.world_mut().get_mut::<maps::Edible>(a).unwrap().nutrition = 4.0;
    app.world_mut().get_mut::<maps::Edible>(b).unwrap().nutrition = 7.99;
    ticks(&mut app, 1);

    // The max is 2 x 2 texels x 2 = 8, and a run gives 3 / 30 of it. b is close to the max: it stops there.
    let food = |e| app.world().get::<maps::Edible>(e).unwrap().nutrition;
    assert!((food(a) - 4.8).abs() < 1e-3, "a: {}", food(a));
    assert!((food(b) - 8.0).abs() < 1e-3, "b: {}", food(b));
}

/// Over one period every plant has exactly one turn, and a tick never takes more than its share of the chunks.
#[test]
fn g2_each_chunk_has_one_turn_per_period() {
    for (w, h, every) in [(256u32, 160u32, 150u32), (4096, 4096, 150), (4096, 4096, 300), (64, 64, 7), (1024, 64, 1)] {
        let index = StillIndex::new(WorldSize { w, h }, 64);
        let n = index.chunks();
        let mut seen = vec![0; n as usize];
        for tick in 0..every as u64 {
            let now: Vec<u32> = chunks_now(&index, every, tick).collect();
            assert!(now.len() as u32 <= n.div_ceil(every), "{w} x {h}, every {every}: {} chunks in tick {tick}", now.len());
            now.iter().for_each(|&c| seen[c as usize] += 1);
        }
        assert!(seen.iter().all(|&s| s == 1), "{w} x {h}, every {every}: a chunk was missed or had two turns");
    }
}

// ---- G3 seed placement --------------------------------------------------------------------------------------------

fn spawn_rock(world: &mut World, x: i32, y: i32) {
    world.spawn((Transform2 { pos: texel(x, y), size: 1.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ln_core::Rgba8::rgb(90, 90, 90)), MapStatic));
}

/// One reproduction run for a single parent (a 1-texel algae at (32, 32), mature, chance 1) in a 64 x 64 world.
fn seed_once(seed: u64, rocks: impl Fn(&mut World), cap: f32) -> (App, Entity) {
    seed_on(seed, rocks, cap, None)
}

fn seed_on(seed: u64, rocks: impl Fn(&mut World), cap: f32, soil: Option<Soil>) -> (App, Entity) {
    let o = GrassObj { size: (1.0, 6.0), seed_age_s: 0.0, seed_chance: 1.0, seed_cap: cap, ..GrassObj::algae() };
    let mut app = grass_app(WorldSize { w: 64, h: 64 }, o.clone(), GrassObj::weed(), seed, (NEVER, 1, NEVER));
    if let Some(s) = soil {
        app.insert_resource(s);
    }
    let parent = spawn_plant(app.world_mut(), GrassKind::Algae, &o, texel(32, 32), 1.0, 0.0);
    rocks(app.world_mut());
    ticks(&mut app, 1);
    (app, parent)
}

/// Soil: the bare share is kept within 3 %, and neither the first plants nor seedlings are ever on bare ground.
#[test]
fn g3_grass_never_starts_on_bare_ground() {
    let ws = WorldSize { w: 1024, h: 1024 };
    for seed in 0..5u64 {
        let soil = Soil::new(&SoilCfg { bare: 0.35, scale: 64.0 }, ws, seed);
        let bare = (0..256 * 256).filter(|i| !soil.grows(IVec2::new(i % 256 * 4, i / 256 * 4))).count() as f32 / 65536.0;
        assert!((bare - 0.35).abs() < 0.03, "seed {seed}: {bare} of the ground is bare");
        let mut rng = SimRng::from_seed(seed);
        for (pos, _) in scatter(ws.w, ws.h, &Scatter { spread: 0.02, size: (2.0, 6.0) }, &mut rng, |c| soil.grows(c)) {
            assert!(soil.grows(ln_core::to_texel(pos)), "seed {seed}: a first plant on bare ground at {pos}");
        }
    }
    // Most of a small world bare, with fine detail: some rings are all bare, some not. No seedling is on bare ground.
    for seed in 0..30u64 {
        let soil = Soil::new(&SoilCfg { bare: 0.6, scale: 4.0 }, WorldSize { w: 64, h: 64 }, seed);
        let (mut app, parent) = seed_on(seed, |_: &mut World| {}, 1.0, Some(soil));
        for (e, t) in app.world_mut().query_filtered::<(Entity, &Transform2), bevy_ecs::prelude::With<Grass>>().iter(app.world()) {
            assert!(e == parent || soil.grows(ln_core::to_texel(t.pos)), "seed {seed}: a seedling on bare ground");
        }
    }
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
        let (mut app, _parent) = seed_once(seed, &rocks, 1.0);
        let world = app.world_mut();
        let m = world.resource::<GrassMetrics>().clone();
        assert_eq!(m.seeded + m.seed_blocked, 1, "one attempt per run");

        let mut plants: Vec<(i32, i32)> = Vec::new();
        for (_, t) in world.query::<(&Grass, &Transform2)>().iter(world) {
            let c = ln_core::to_texel(t.pos);
            plants.push((c.x, c.y));
        }
        // Each plant is on its own texel, none on a rock; the seedling is on the parent's ring.
        let mut seen = std::collections::HashSet::new();
        for p in &plants {
            assert!(seen.insert(*p), "two plants on {p:?}");
        }
        let rock_set: std::collections::HashSet<(i32, i32)> = rock_at_set(world);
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
    let (app, _) = seed_once(1, ring, 1.0);
    let m = app.world().resource::<GrassMetrics>();
    assert_eq!(m.seeded, 0);
    assert_eq!(m.seed_blocked, 1);
}

#[test]
fn g3_at_the_cap_nothing_spawns() {
    // cap × w × h = 0.0001 × 4096 = 0.41 texels, and the parent alone is 1 texel.
    let (app, _) = seed_once(2, |_: &mut World| {}, 0.0001);
    let m = app.world().resource::<GrassMetrics>();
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
fn g4_a_wave_repaints_colour() {
    let weed = GrassObj { size: (12.0, 12.0), cover: 0.5, height: (0.0, 0.0), ..GrassObj::weed() };
    let mut app = grass_app(WorldSize { w: 64, h: 64 }, GrassObj::algae(), weed.clone(), 3, (NEVER, NEVER, 1));
    spawn_plant(app.world_mut(), GrassKind::Weed, &weed, texel(20, 20), 12.0, 0.0);
    let snapshot = |a: &App| -> Vec<Presence32> { a.world().resource::<ColorMap>().layers[0].level(Lod::L3).to_vec() };
    ticks(&mut app, 1);
    let before = snapshot(&app);
    ticks(&mut app, 1);
    assert_ne!(before, snapshot(&app), "a wave must change the painted colour");
}
