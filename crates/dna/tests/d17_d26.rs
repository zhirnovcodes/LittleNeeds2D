//! D17-D26 of the dna tech document (v0.1.0, DNA by entity ID and the DNA map on LOD levels). Headless Apps (time, core,
//! maps, dna) with LOD on, and pure calls. Seeds are fixed. Each App test runs at most 3 ticks after setup.

use std::time::Duration;

use actions::{SpawnKind, SpawnRequest};
use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Resource, ResMut, World};
use bevy_math::{Mat4, UVec2, Vec2};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{CorePlugin, IVec2, Layer, Lod, SimRng, SimTick};
use lod::{LodSettings, LodState, Viewport};
use maps::grid::{TexRect, WorldSize};
use maps::{CollisionLayer, MapsPlugin};
use stats::{DnaRef, Sex};
use vision::LongRangeVision;

use dna::aging::Age;
use dna::build::{build_creature, read_back};
use dna::chain::{ChainKind, Dna, Gene};
use dna::genes::{AgingGene, RenderGene, VisionGene};
use dna::mix::{blend, Mutation};
use dna::repro::{dna_of, roll, Born, Fetus, Fertile, Pregnant};
use dna::species::{load_species, SpeciesId};
use dna::world::{share, DnaMap};
use dna::{DnaConfig, DnaMetrics, DnaPlugin};

const TICK_NS: u64 = 33_333_334;
const MINNOW: &str = include_str!("../assets/minnow.ron");
const PIKE: &str = include_str!("../assets/pike.ron");

/// The world of the LOD tests: 512 x 512 cells, zoom 8, the camera at cell (256, 256).
const WS: WorldSize = WorldSize { w: 512, h: 512 };
const CAMERA: f32 = 25.65;

// ---- helpers ------------------------------------------------------------------------------------

fn load(text: &str, species: u16) -> Dna {
    let mut d = load_species(text).expect("species file loads").with_species(SpeciesId(species));
    // These tests are about the DNA steps, not age: every creature breeds from birth (maturity 0). The maturity rules
    // are in mc_maturity.rs.
    let mut aging = AgingGene::from_mat(&d.mat(ChainKind::Aging, 0));
    aging.maturity = 0.0;
    set_chain(&mut d, ChainKind::Aging, 0, aging.to_mat());
    d
}

fn minnow() -> Dna {
    load(MINNOW, 0)
}

fn pike() -> Dna {
    load(PIKE, 1)
}

fn set_chain(dna: &mut Dna, kind: ChainKind, tag: u16, value: Mat4) {
    let c = dna.chains.iter_mut().find(|c| c.kind == kind && c.tag == tag).expect("chain exists");
    c.value = value;
}

/// Builds a creature in a bare World (no App, no systems).
fn spawn(world: &mut World, dna: Dna, sex: Sex, pos: Vec2, age: f32) -> Entity {
    let mut queue = bevy_ecs::world::CommandQueue::default();
    let e = {
        let mut cmd = bevy_ecs::prelude::Commands::new(&mut queue, world);
        build_creature(&mut cmd, dna, sex, pos, age)
    };
    queue.apply(world);
    e
}

/// The DNA entity of a creature (its DnaRef).
fn dna_id(app: &App, creature: Entity) -> Entity {
    app.world().get::<DnaRef>(creature).expect("creature has a DnaRef").0
}

/// One tick runs first, so the state is built (Startup) and the map sized.
fn app(take_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 9 })
        .add_plugins(MapsPlugin { size: WorldSize { w: 256, h: 160 }, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(DnaPlugin)
        .insert_resource(DnaConfig { take_every_ticks: take_every, expire_every_ticks: 30, age_every_ticks: 1, age_speed: 1.0 })
        .init_resource::<Rec>()
        .add_systems(Last, record)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// LOD on: the 512 x 512 world, zoom 8, the camera at `centre` metres.
fn app_lod(centre: f32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 9 })
        .add_plugins(MapsPlugin {
            size: WS,
            comfort_every: 15,
            comfort_offset: 0,
            lod: lod_settings(),
            ..MapsPlugin::default()
        })
        .add_plugins(DnaPlugin)
        .insert_resource(DnaConfig { take_every_ticks: 1, expire_every_ticks: 30, age_every_ticks: 1, age_speed: 1.0 })
        .insert_resource(Viewport { centre: Vec2::splat(centre), size_m: Vec2::ZERO, zoom: 8.0 })
        .init_resource::<Rec>()
        .add_systems(Last, record)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// LOD settings for the 512 world: screen 240 x 135 px at zoom 8 and chunk 16 cells, so the zone windows (A 64, B 128,
/// C 256 cells) are smaller than the world and zone D exists. The zone order is the one of 1920 x 1080 and chunk 64.
fn lod_settings() -> LodSettings {
    LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: UVec2::new(240, 135), chunk: 16, ..LodSettings::default() }
}

/// Messages seen by the test, recorded in Last.

#[derive(Resource, Default)]
struct Rec {
    born: Vec<Born>,
}

fn record(mut b: MessageReader<Born>, mut rec: ResMut<Rec>) {
    for m in b.read() {
        rec.born.push(*m);
    }
}

fn run_ticks(app: &mut App, n: u64) {
    let target = app.world().resource::<SimTick>().0 + n;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn metrics(app: &App) -> DnaMetrics {
    *app.world().resource::<DnaMetrics>()
}

/// Stamps a sample of the DNA entity `dna` on the 3x3 cells around `pos` (Ground). Runs one tick first (the state).
fn put_sample(app: &mut App, dna: Entity, pos: Vec2, expires: u64) -> u32 {
    run_ticks(app, 1);
    let c = ln_core::to_texel(pos);
    let rect = TexRect { x0: c.x - 1, y0: c.y - 1, x1: c.x + 2, y1: c.y + 2 };
    let st = app.world().resource::<LodState>().clone();
    app.world_mut()
        .resource_mut::<DnaMap>()
        .stamp(&st, dna, rect, CollisionLayer::Ground, expires)
        .expect("sample on the map")
}

/// A pregnant female whose fetus is one tick from birth (age -0.5 / 30 and one tick of ageing).
fn pregnant_mother(app: &mut App, pos: Vec2) -> (Entity, Entity) {
    let mother = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let fetus = app.world_mut().spawn((Fetus, Age(-0.5 / 30.0), ChildOf(mother), minnow(), Sex::Female)).id();
    app.world_mut().entity_mut(mother).insert(Pregnant { fetus });
    (mother, fetus)
}

fn lod_state(app: &App) -> LodState {
    app.world().resource::<LodState>().clone()
}

/// The samples found in one texel of a level.
fn count_at(app: &App, lod: Lod, cell: IVec2) -> usize {
    app.world().resource::<DnaMap>().samples_in(CollisionLayer::Ground, lod, lod.texel_of(cell)).count()
}

// ---- D17 ----------------------------------------------------------------------------------------

/// D17: insemination fails when the father's DNA is gone. The sample is removed, the female stays ready.
#[test]
fn d17_take_fails_without_the_fathers_dna() {
    let mut app = app(1);
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let female = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let id = dna_id(&app, male);
    put_sample(&mut app, id, pos, 100_000);
    app.world_mut().despawn(male);
    app.world_mut().spawn(minnow());
    run_ticks(&mut app, 1);
    assert!(app.world().get::<Pregnant>(female).is_none(), "no pregnancy");
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "the sample is removed");
    let m = metrics(&app);
    assert_eq!((m.failed_takes, m.takes), (1, 0), "{m:?}");
    assert!(app.world().get::<Fertile>(female).unwrap().ready_in <= 0.0, "the female stays ready");
}

// ---- D18 ----------------------------------------------------------------------------------------

/// D18: a male without DNA sprays nothing.
#[test]
fn d18_spray_without_dna_sprays_nothing() {
    let mut app = app(5);
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    run_ticks(&mut app, 1);
    let id = dna_id(&app, male);
    app.world_mut().despawn(id);
    app.world_mut().write_message(SpawnRequest { kind: SpawnKind::Dna, parent: male, pos, layer: Layer::Ground });
    run_ticks(&mut app, 1);
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "no sample");
    let m = metrics(&app);
    assert_eq!((m.failed_sprays, m.sprays), (1, 0), "{m:?}");
}

// ---- D19 ----------------------------------------------------------------------------------------

/// D19: a female without DNA can't conceive, and the sample she passed stays on the map.
#[test]
fn d19_female_without_dna_leaves_the_sample() {
    let mut app = app(1);
    let pos = Vec2::new(10.0, 10.0);
    let female = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let donor = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let id = dna_id(&app, donor);
    put_sample(&mut app, id, pos, 100_000);
    let own = dna_id(&app, female);
    app.world_mut().despawn(own);
    run_ticks(&mut app, 1);
    assert!(app.world().get::<Pregnant>(female).is_none(), "no pregnancy");
    assert_eq!(app.world().resource::<DnaMap>().alive(), 1, "the sample stays");
    let m = metrics(&app);
    assert_eq!((m.failed_takes, m.conceptions), (1, 0), "{m:?}");
}

// ---- D20 ----------------------------------------------------------------------------------------

/// D20: birth fails without the mother's DNA, or without the fetus's. One tick per case: no Born, no Pregnant, no fetus
/// entity, failed_births 1.
#[test]
fn d20_birth_fails_without_dna() {
    let pos = Vec2::new(12.0, 8.0);

    let mut a = app(1);
    let (mother, fetus) = pregnant_mother(&mut a, pos);
    let own = dna_id(&a, mother);
    a.world_mut().despawn(own);
    run_ticks(&mut a, 1);
    assert!(a.world().get::<Pregnant>(mother).is_none(), "mother: pregnancy ended");
    assert!(a.world().get_entity(fetus).is_err(), "mother: fetus gone");
    assert!(a.world().resource::<Rec>().born.is_empty(), "mother: no Born");
    assert_eq!(metrics(&a).failed_births, 1, "mother: one failed birth");

    let mut b = app(1);
    let (mother, fetus) = pregnant_mother(&mut b, pos);
    b.world_mut().entity_mut(fetus).remove::<Dna>();
    run_ticks(&mut b, 1);
    assert!(b.world().get::<Pregnant>(mother).is_none(), "fetus: pregnancy ended");
    assert!(b.world().get_entity(fetus).is_err(), "fetus: fetus gone");
    assert!(b.world().resource::<Rec>().born.is_empty(), "fetus: no Born");
    assert_eq!(metrics(&b).failed_births, 1, "fetus: one failed birth");
}

// ---- D21 ----------------------------------------------------------------------------------------

/// D21: DnaRef names the creature's own DNA. For a pregnant female dna_of gives her DNA, not the fetus's. After a
/// birth the child's DnaRef is the fetus entity.
#[test]
fn d21_dna_ref_names_own_dna() {
    let mut world = World::new();
    let mother = spawn(&mut world, minnow(), Sex::Female, Vec2::new(3.0, 3.0), 0.0);
    assert_eq!(read_back(&world, mother), minnow(), "the DnaRef holds the DNA given");

    let fetus = world.spawn((Fetus, Age(-20.0), ChildOf(mother), pike(), Sex::Female)).id();
    world.entity_mut(mother).insert(Pregnant { fetus });
    let mut ref_q = world.query::<&DnaRef>();
    let mut dna_q = world.query::<&Dna>();
    let refs = ref_q.query(&world);
    let dnas = dna_q.query(&world);
    let found = dna_of(mother, &refs, &dnas).expect("her DNA");
    assert_eq!(*found, minnow(), "her DNA, not the fetus's");
    assert_ne!(*found, pike());

    let mut app = app(1);
    let (mother, fetus) = pregnant_mother(&mut app, Vec2::new(12.0, 8.0));
    run_ticks(&mut app, 1);
    let child = app.world().resource::<Rec>().born.first().expect("born").child;
    assert_eq!(mother, app.world().resource::<Rec>().born[0].mother);
    assert_eq!(dna_id(&app, child), fetus, "the child's DnaRef is the fetus entity");
}

// ---- D22 ----------------------------------------------------------------------------------------

/// D22: a spray is in the right texels at every level of its cells, and removal clears them all. Zone A (the camera's).
#[test]
fn d22_spray_is_at_every_level_and_removal_clears_them() {
    let st = LodState::build(
        &lod_settings(),
        WS,
        &Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 },
    );
    let cell = IVec2::new(256, 256);
    assert_eq!(st.zone_of(cell), lod::Zone::A, "the cell is in zone A");
    let mut map = DnaMap::new(&st);
    let donor = World::new().spawn_empty().id();
    let rect = TexRect { x0: 255, y0: 255, x1: 258, y1: 258 };
    let idx = map.stamp(&st, donor, rect, CollisionLayer::Ground, 100).expect("stamped");
    for lod in Lod::ALL {
        assert!(st.has(lod, cell), "level {} is present in zone A", lod.0);
        for (x, y) in rect.cells() {
            let t = lod.texel_of(IVec2::new(x, y));
            assert_eq!(map.samples_in(CollisionLayer::Ground, lod, t).count(), 1, "level {} texel {t}", lod.0);
        }
    }
    let removed = map.remove(&st, idx).expect("removed");
    assert_eq!(removed.rect, rect);
    for lod in Lod::ALL {
        for (x, y) in rect.cells() {
            let t = lod.texel_of(IVec2::new(x, y));
            assert_eq!(map.samples_in(CollisionLayer::Ground, lod, t).count(), 0, "level {} texel {t} cleared", lod.0);
        }
    }
}

// ---- D23 ----------------------------------------------------------------------------------------

/// D23: the share follows the formula. A 3 x 3 square inside one texel: 1 per cell at level 3, 9/16 at level 1, 9/64 at
/// level 0. On levels 2 to 0 each share is the mean of the four finer ones. candidates gives the same values in zone A
/// and in zone D. The roll at share 1 always succeeds, at share 0 never.
#[test]
fn d23_share_follows_the_formula() {
    let square = TexRect { x0: 8, y0: 8, x1: 11, y1: 11 };
    assert!((share(square, Lod::L3, IVec2::new(8, 8)) - 1.0).abs() < 1e-6);
    assert!((share(square, Lod::L3, IVec2::new(10, 10)) - 1.0).abs() < 1e-6);
    assert!(share(square, Lod::L3, IVec2::new(11, 11)).abs() < 1e-6);
    assert!((share(square, Lod::L1, IVec2::new(2, 2)) - 9.0 / 16.0).abs() < 1e-6);
    assert!((share(square, Lod::L0, IVec2::new(1, 1)) - 9.0 / 64.0).abs() < 1e-6);

    // Mean of the four finer shares, for every texel of the 16 x 16 area around the square.
    for k in 0..3u8 {
        for ty in 0..(16 >> (3 - k)) {
            for tx in 0..(16 >> (3 - k)) {
                let t = IVec2::new(tx, ty);
                let coarse = share(square, Lod(k), t);
                let mut sum = 0.0;
                for dy in 0..2 {
                    for dx in 0..2 {
                        sum += share(square, Lod(k + 1), IVec2::new(2 * tx + dx, 2 * ty + dy));
                    }
                }
                assert!((coarse - sum / 4.0).abs() < 1e-6, "level {k} texel {t:?}: {coarse} vs mean {}", sum / 4.0);
            }
        }
    }

    // candidates in zone A (the camera's) and zone D (far from it), at the cells' finest level. Zone A: the 3 x 3
    // square covers 9 texels of level 3, each with share 1. Zone D: the square lies in one texel, share 9 / cells in it.
    let vp = Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 };
    let st = LodState::build(&lod_settings(), WS, &vp);
    let mut map = DnaMap::new(&st);
    let donor = World::new().spawn_empty().id();
    let zone_a = TexRect { x0: 255, y0: 255, x1: 258, y1: 258 };
    let zone_d = TexRect { x0: 100, y0: 100, x1: 103, y1: 103 };
    assert_eq!(st.zone_of(IVec2::new(101, 101)), lod::Zone::D, "the cell is in zone D");
    map.stamp(&st, donor, zone_a, CollisionLayer::Ground, 100).unwrap();
    map.stamp(&st, donor, zone_d, CollisionLayer::Ground, 100).unwrap();
    let mut out = Vec::new();
    map.candidates(&st, CollisionLayer::Ground, zone_a, &mut out);
    assert_eq!(st.hi_at(IVec2::new(256, 256)), Lod::L3);
    assert_eq!(out.len(), 9, "nine texels of level 3");
    assert!(out.iter().all(|&(_, v)| (v - 1.0).abs() < 1e-6), "zone A shares are 1");
    out.clear();
    map.candidates(&st, CollisionLayer::Ground, zone_d, &mut out);
    let hi = st.hi_at(IVec2::new(101, 101));
    let n = hi.cells_per_texel() as f32;
    assert_eq!(out.len(), 1, "one texel of level {}", hi.0);
    assert!((out[0].1 - 9.0 / (n * n)).abs() < 1e-6, "zone D share");

    // The roll: share 1 always succeeds, share 0 never does.
    let mut rng = SimRng::from_seed(21);
    for _ in 0..1000 {
        assert!(roll(&mut rng, 1.0));
        assert!(!roll(&mut rng, 0.0));
    }
}

// ---- D24 ----------------------------------------------------------------------------------------

/// D24: samples survive a camera move. One sample, the camera moved 2 chunks (128 cells, 12.8 m): it is found at every
/// level its cells now have, and one remove leaves every texel empty.
#[test]
fn d24_samples_survive_a_camera_move() {
    let mut app = app_lod(CAMERA);
    run_ticks(&mut app, 1);
    let donor = app.world_mut().spawn_empty().id();
    let cell = IVec2::new(256, 256);
    let st = lod_state(&app);
    let rect = TexRect { x0: 255, y0: 255, x1: 258, y1: 258 };
    let idx = app
        .world_mut()
        .resource_mut::<DnaMap>()
        .stamp(&st, donor, rect, CollisionLayer::Ground, 1_000_000)
        .expect("stamped");
    run_ticks(&mut app, 1);

    app.world_mut().resource_mut::<Viewport>().centre += Vec2::splat(12.8);
    run_ticks(&mut app, 2);

    let st = lod_state(&app);
    let mut levels = 0;
    for lod in Lod::ALL {
        if st.has(lod, cell) {
            levels += 1;
            assert_eq!(count_at(&app, lod, cell), 1, "level {} after the move", lod.0);
        }
    }
    assert!(levels >= 2, "the cell has several levels");
    let removed = app.world_mut().resource_mut::<DnaMap>().remove(&st, idx);
    assert!(removed.is_some());
    for lod in Lod::ALL {
        if st.has(lod, cell) {
            assert_eq!(count_at(&app, lod, cell), 0, "level {} empty after remove", lod.0);
        }
    }
}

// ---- D25 ----------------------------------------------------------------------------------------

/// D25: the new genes round-trip and default to 0. A file without the fields loads 0 for both. Set values survive
/// DNA -> creature -> read_back. LongRangeVision exists only when long_range > range.
#[test]
fn d25_new_genes_round_trip_and_default_to_zero() {
    let d = minnow();
    assert_eq!(VisionGene::from_mat(&d.mat(ChainKind::Vision, 0)).long_range, 0, "no field: 0");
    assert_eq!(RenderGene::from_mat(&d.mat(ChainKind::Render, 0)).sprite, 0, "no field: 0");
    let base = VisionGene::from_mat(&d.mat(ChainKind::Vision, 0));

    let mut edited = d.clone();
    let far = VisionGene { long_range: base.range + 50, ..base };
    set_chain(&mut edited, ChainKind::Vision, 0, far.to_mat());
    set_chain(&mut edited, ChainKind::Render, 0, RenderGene { color: RenderGene::from_mat(&d.mat(ChainKind::Render, 0)).color, sprite: 7 }.to_mat());
    let mut world = World::new();
    let e = spawn(&mut world, edited.clone(), Sex::Female, Vec2::new(2.0, 2.0), 0.0);
    assert_eq!(read_back(&world, e), edited, "the set values survive the round trip");
    let lr = world.get::<LongRangeVision>(e).expect("long range vision");
    assert_eq!(lr.range, base.range + 50);

    let mut same = d.clone();
    set_chain(&mut same, ChainKind::Vision, 0, VisionGene { long_range: base.range, ..base }.to_mat());
    let e = spawn(&mut world, same, Sex::Female, Vec2::new(2.0, 2.0), 0.0);
    assert!(world.get::<LongRangeVision>(e).is_none(), "long_range equal to range: none");
    let e = spawn(&mut world, d, Sex::Female, Vec2::new(2.0, 2.0), 0.0);
    assert!(world.get::<LongRangeVision>(e).is_none(), "long_range 0: none");
}

// ---- D26 ----------------------------------------------------------------------------------------

/// D26: the sprite is not mixed. Two parents that differ only in sprite (same colour, no anomalies) and the same seed
/// give the same child, sprite included: the Choice draws the generator's next u16 whatever the parents hold.
#[test]
fn d26_sprite_is_not_mixed() {
    let with_sprite = |sprite: u16| {
        let mut d = minnow();
        set_chain(&mut d, ChainKind::Render, 0, RenderGene { color: RenderGene::from_mat(&minnow().mat(ChainKind::Render, 0)).color, sprite }.to_mat());
        d
    };
    let mu = Mutation { chance: 0.0, scale: 0.0 };
    let mut a_rng = SimRng::from_seed(7);
    let mut b_rng = SimRng::from_seed(7);
    let a = blend(&with_sprite(3), &with_sprite(3), mu, &mut a_rng);
    let b = blend(&with_sprite(60_000), &with_sprite(9), mu, &mut b_rng);
    assert_eq!(a, b, "the child is the same whatever the parents' sprites");
}

// ---- D27 ----------------------------------------------------------------------------------------

/// D27: a map made before the LOD state is built is empty to read, and a sample stamped then is found after rebuild.
#[test]
fn d27_map_is_usable_before_its_first_rebuild() {
    let mut map = DnaMap::new(&LodState::default());
    let vp = Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 };
    let st = LodState::build(&lod_settings(), WS, &vp);
    let cell = IVec2::new(256, 256);
    let rect = TexRect { x0: 255, y0: 255, x1: 258, y1: 258 };
    let donor = World::new().spawn_empty().id();
    map.stamp(&st, donor, rect, CollisionLayer::Ground, 100).expect("stored");
    let mut out = Vec::new();
    map.candidates(&st, CollisionLayer::Ground, rect, &mut out);
    assert!(out.is_empty(), "no candidates before the rebuild");
    for lod in Lod::ALL {
        assert_eq!(map.samples_in(CollisionLayer::Ground, lod, lod.texel_of(cell)).count(), 0, "level {} before", lod.0);
    }
    map.rebuild(&st);
    for lod in Lod::ALL {
        assert_eq!(map.samples_in(CollisionLayer::Ground, lod, lod.texel_of(cell)).count(), 1, "level {} after", lod.0);
    }
}
