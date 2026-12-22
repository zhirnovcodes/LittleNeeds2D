//! Maturity and creature comfort (maturity-comfort spec, sections A and B): MC-1 to MC-6. Each test checks one guarantee,
//! at most three frames after its set-up, with fixed seeds and exact values.

use std::time::Duration;

use actions::{SpawnKind, SpawnRequest};
use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Commands, World};
use bevy_ecs::world::CommandQueue;
use bevy_math::{Mat4, Vec2};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{Curve, CorePlugin, Layer, SimTick};
use maps::grid::WorldSize;
use maps::{ComfortSource, MapsPlugin};
use stats::{Dead, DnaRef, Sex};

use dna::aging::{is_mature, Age, AgedBase, Aging};
use dna::build::build_creature;
use dna::chain::{ChainKind, Dna, Gene};
use dna::genes::{AgingGene, FemaleGene, GeneticsGene, MaleGene};
use dna::repro::Pregnant;
use dna::species::{load_species, SpeciesId};
use dna::world::DnaMap;
use dna::{DnaConfig, DnaMetrics, DnaPlugin};

const TICK_NS: u64 = 33_333_334;
const MINNOW: &str = include_str!("../assets/minnow.ron");

// ---- helpers ------------------------------------------------------------------------------------

fn minnow() -> Dna {
    load_species(MINNOW).expect("species file loads").with_species(SpeciesId(0))
}

fn set_chain(dna: &mut Dna, kind: ChainKind, tag: u16, value: Mat4) {
    let c = dna.chains.iter_mut().find(|c| c.kind == kind && c.tag == tag).expect("chain exists");
    c.value = value;
}

/// The DNA with its maturity age set (Aging, element 2).
fn with_maturity(mut d: Dna, maturity: f32) -> Dna {
    let mut a = AgingGene::from_mat(&d.mat(ChainKind::Aging, 0));
    a.maturity = maturity;
    set_chain(&mut d, ChainKind::Aging, 0, a.to_mat());
    d
}

/// The DNA with its match threshold set (Genetics), so that any sample matches.
fn with_match_min(mut d: Dna, match_min: f32) -> Dna {
    let mut g = GeneticsGene::from_mat(&d.mat(ChainKind::Genetics, 0));
    g.match_min = match_min;
    set_chain(&mut d, ChainKind::Genetics, 0, g.to_mat());
    d
}

/// Builds a creature in a bare World (no App, no systems).
fn spawn(world: &mut World, dna: Dna, sex: Sex, pos: Vec2, age: f32) -> Entity {
    let mut queue = CommandQueue::default();
    let e = {
        let mut cmd = Commands::new(&mut queue, world);
        build_creature(&mut cmd, dna, sex, pos, age)
    };
    queue.apply(world);
    e
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 9 })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(DnaPlugin)
        .insert_resource(DnaConfig { take_every_ticks: 1, expire_every_ticks: 30, age_every_ticks: 1, age_speed: 1.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

fn run_ticks(app: &mut App, n: u64) {
    let target = now(app) + n;
    while now(app) < target {
        app.update();
    }
}

fn metrics(app: &App) -> DnaMetrics {
    *app.world().resource::<DnaMetrics>()
}

fn dna_id(app: &App, creature: Entity) -> Entity {
    app.world().get::<DnaRef>(creature).expect("creature has a DnaRef").0
}

/// Puts a spray sample of the DNA entity `dna` on the 3 x 3 cells around `pos` (Ground). One tick runs first, so the LOD
/// state is built and the map sized.
fn put_sample(app: &mut App, dna: Entity, pos: Vec2, expires: u64) {
    run_ticks(app, 1);
    let c = ln_core::to_texel(pos);
    let rect = maps::grid::TexRect { x0: c.x - 1, y0: c.y - 1, x1: c.x + 2, y1: c.y + 2 };
    let st = app.world().resource::<lod::LodState>().clone();
    app.world_mut()
        .resource_mut::<DnaMap>()
        .stamp(&st, dna, rect, maps::CollisionLayer::Ground, expires)
        .expect("sample on the map");
}

// ---- MC-1 ---------------------------------------------------------------------------------------

/// MC-1: is_mature(a, age) is age >= maturity. Pure: no frames.
#[test]
fn mc1_is_mature_is_age_at_least_maturity() {
    let flat = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).unwrap();
    let a = Aging {
        lifespan: 100.0,
        maturity: 10.0,
        curves: [flat.clone(), flat.clone(), flat.clone(), flat.clone(), flat],
        base: AgedBase { size: 1.0, max_speed: 1.0, metabolism: 1.0, recovery: 1.0, health_regen: 0.5 },
    };
    assert!(!is_mature(&a, 9.5), "9.5 s is before maturity 10");
    assert!(is_mature(&a, 10.0), "exactly maturity is mature");
    assert!(is_mature(&a, 10.5), "10.5 s is after maturity 10");
}

// ---- MC-2 ---------------------------------------------------------------------------------------

/// MC-2: an immature female takes nothing from a sample; a mature one conceives from it. One sample of share 1 on her
/// footprint, match_min 0. At age 5 (maturity 10) the sample stays and nothing is taken; at age 15 she conceives.
#[test]
fn mc2_an_immature_female_takes_nothing_and_a_mature_one_conceives() {
    let mut app = app();
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let female_dna = with_match_min(with_maturity(minnow(), 10.0), 0.0);
    let female = spawn(app.world_mut(), female_dna, Sex::Female, pos, 5.0);
    let id = dna_id(&app, male);
    put_sample(&mut app, id, pos, 100_000);
    run_ticks(&mut app, 1);
    assert_eq!(app.world().resource::<DnaMap>().alive(), 1, "the sample is still there");
    assert_eq!(metrics(&app).takes, 0, "the immature female takes nothing");
    assert!(app.world().get::<Pregnant>(female).is_none());

    app.world_mut().get_mut::<Age>(female).expect("female has an Age").0 = 15.0;
    run_ticks(&mut app, 1);
    assert!(app.world().get::<Pregnant>(female).is_some(), "the mature female conceives");
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "the sample was claimed");
}

// ---- MC-3 ---------------------------------------------------------------------------------------

/// MC-3: a spray from a male below his maturity age stamps no sample and counts in immature_sprays; the same spray from
/// him at maturity stamps one.
#[test]
fn mc3_a_spray_from_an_immature_male_stamps_nothing() {
    let mut app = app();
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), with_maturity(minnow(), 10.0), Sex::Male, pos, 5.0);

    app.world_mut().write_message(SpawnRequest { kind: SpawnKind::Dna, parent: male, pos, layer: Layer::Ground });
    run_ticks(&mut app, 1);
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "no sample from an immature male");
    assert_eq!(metrics(&app).immature_sprays, 1, "counted as an immature spray");

    app.world_mut().get_mut::<Age>(male).expect("male has an Age").0 = 15.0;
    app.world_mut().write_message(SpawnRequest { kind: SpawnKind::Dna, parent: male, pos, layer: Layer::Ground });
    run_ticks(&mut app, 1);
    assert_eq!(app.world().resource::<DnaMap>().alive(), 1, "a mature male's spray stamps a sample");
    assert_eq!(metrics(&app).immature_sprays, 1, "only the first spray was immature");
}

// ---- MC-4 ---------------------------------------------------------------------------------------

/// MC-4: the new gene fields round-trip through the matrix, and a species file without them loads with the defaults
/// (maturity 0, male comfort -0.1, female comfort +0.1). Pure: no frames.
#[test]
fn mc4_gene_round_trip_and_defaults() {
    let d = minnow();
    let aging = AgingGene { gestation: 20.0, lifespan: 300.0, maturity: 60.0 };
    assert_eq!(AgingGene::from_mat(&aging.to_mat()), aging, "Aging round trip");
    let male = MaleGene { comfort: 0.37, ..MaleGene::from_mat(&d.mat(ChainKind::Male, 0)) };
    assert_eq!(MaleGene::from_mat(&male.to_mat()), male, "Male round trip");
    let female = FemaleGene { comfort: -0.25, ..FemaleGene::from_mat(&d.mat(ChainKind::Female, 0)) };
    assert_eq!(FemaleGene::from_mat(&female.to_mat()), female, "Female round trip");

    // The same file with the new fields left out.
    let old = MINNOW.replace(", maturity: 60.0", "").replace(", comfort: -0.1", "").replace(", comfort: 0.1", "");
    assert!(!old.contains("maturity: 60") && !old.contains("comfort: -0.1") && !old.contains("comfort: 0.1"), "the new fields are gone");
    let old = load_species(&old).expect("a file without the new fields loads").with_species(SpeciesId(0));
    assert_eq!(AgingGene::from_mat(&old.mat(ChainKind::Aging, 0)).maturity, 0.0, "maturity defaults to 0");
    assert_eq!(MaleGene::from_mat(&old.mat(ChainKind::Male, 0)).comfort, -0.1, "male comfort defaults to -0.1");
    assert_eq!(FemaleGene::from_mat(&old.mat(ChainKind::Female, 0)).comfort, 0.1, "female comfort defaults to +0.1");
}

// ---- MC-5 ---------------------------------------------------------------------------------------

/// MC-5: a creature's ComfortSource is its sex's gene value: a male of this DNA has -0.1, a female +0.1. Built in a bare
/// World, so no frames.
#[test]
fn mc5_a_creature_has_its_sexs_comfort() {
    let mut world = World::new();
    let male = spawn(&mut world, minnow(), Sex::Male, Vec2::new(5.0, 5.0), 20.0);
    let female = spawn(&mut world, minnow(), Sex::Female, Vec2::new(5.0, 5.0), 20.0);
    assert_eq!(world.get::<ComfortSource>(male).expect("a male has a source").0, -0.1, "male comfort");
    assert_eq!(world.get::<ComfortSource>(female).expect("a female has a source").0, 0.1, "female comfort");
}

// ---- MC-6 ---------------------------------------------------------------------------------------

/// MC-6: a dead creature has no ComfortSource (its corpse adds nothing to the map).
#[test]
fn mc6_a_dead_creature_has_no_comfort_source() {
    let mut app = app();
    let c = spawn(app.world_mut(), minnow(), Sex::Male, Vec2::new(5.0, 5.0), 20.0);
    assert!(app.world().get::<ComfortSource>(c).is_some(), "alive: it has a source");
    app.world_mut().entity_mut(c).insert(Dead);
    run_ticks(&mut app, 1);
    assert!(app.world().get::<ComfortSource>(c).is_none(), "dead: no source");
}
