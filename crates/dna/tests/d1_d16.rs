//! D1-D16 of the approved dna tech document (section 7). Pure tests call the functions directly; the others run
//! headless Apps (time, core, maps, dna) or a bare World for building and despawning.

use std::time::Duration;

use actions::{SpawnKind, SpawnRequest};
use bevy_app::{App, Last};
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Commands, Resource, ResMut, World};
use bevy_ecs::world::CommandQueue;
use bevy_math::{Mat4, Vec2, Vec4};
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{Curve, CorePlugin, IVec2, Layer, Lod, Render, SimRng, SimTick, Transform2};
use maps::grid::{TexRect, WorldSize};
use maps::{CollisionLayer, ComfortSource, Edible, MapsPlugin};
use needs::{Advertisers, NeedCurves};
use physics::{Dynamic, RigidBody};
use stats::{Bio as StatsBio, Dangers, Dead, DnaRef, Sex, StatRates, Stats};
use vision::{NearSightedVision, VisionTargets};

use actions::ActionRates;
use dna::aging::{aged, Age, AgedBase, Aging};
use dna::build::{build_creature, build_poop, read_back, Species};
use dna::chain::{signature, ChainKind, Dna, DnaChain, Gene, REQUIRED};
use dna::genes::{
    ActionGene, AdvertiserGene, AgeCurveGene, AgingGene, BioGene, BodyGene, DangerGene, FemaleGene, GeneticsGene, MaleGene,
    NeedAiGene, NeedCurveGene, PoopGene, RenderGene, StarveCurveGene, StartStatsGene, StatRatesGene, VisionGene,
};
use dna::mix::{match_score, mix};
use dna::repro::{birth_pos, Born, Fertile, Fetus, Pregnant};
use dna::species::{load_species, parse_species, SpeciesBorn, SpeciesId, SpeciesRegistry};
use dna::world::DnaMap;
use lod::{LodSettings, LodState, Viewport};
use dna::{DnaConfig, DnaMetrics, DnaPlugin};

const TICK_NS: u64 = 33_333_334;
const MINNOW: &str = include_str!("../assets/minnow.ron");
const CARP: &str = include_str!("../assets/carp.ron");
const PIKE: &str = include_str!("../assets/pike.ron");
const BROKEN: &str = include_str!("../assets/broken.ron");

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

fn mat_of(dna: &Dna, kind: ChainKind, tag: u16) -> Mat4 {
    dna.mat(kind, tag)
}

fn set_chain(dna: &mut Dna, kind: ChainKind, tag: u16, value: Mat4) {
    let c = dna.chains.iter_mut().find(|c| c.kind == kind && c.tag == tag).expect("chain exists");
    c.value = value;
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

fn app(take_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 9 })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(DnaPlugin)
        .insert_resource(DnaConfig { take_every_ticks: take_every, expire_every_ticks: 30, age_every_ticks: 1, age_speed: 1.0 })
        .init_resource::<Rec>()
        .add_systems(Last, record)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// Messages seen by the test, recorded in Last (as the actions tests do).
#[derive(Resource, Default)]
struct Rec {
    born: Vec<Born>,
    species: Vec<SpeciesBorn>,
    spawns: Vec<SpawnRequest>,
}

fn record(mut b: MessageReader<Born>, mut s: MessageReader<SpeciesBorn>, mut r: MessageReader<SpawnRequest>, mut rec: ResMut<Rec>) {
    for m in b.read() {
        rec.born.push(*m);
    }
    for m in s.read() {
        rec.species.push(m.clone());
    }
    for m in r.read() {
        rec.spawns.push(*m);
    }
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

/// A Dna with the given optional keys (and one Bio chain): for the pure match tests.
fn keyed(optional: &[(ChainKind, u16)]) -> Dna {
    let mut v = vec![DnaChain { kind: ChainKind::Bio, tag: 0, value: Mat4::ZERO }];
    for (k, t) in optional {
        v.push(DnaChain { kind: *k, tag: *t, value: Mat4::ZERO });
    }
    Dna::new(SpeciesId(0), v)
}

/// A copy of d with its Genetics edited.
fn with_genetics(mut d: Dna, f: impl FnOnce(&mut GeneticsGene)) -> Dna {
    let mut g = GeneticsGene::from_mat(&mat_of(&d, ChainKind::Genetics, 0));
    f(&mut g);
    set_chain(&mut d, ChainKind::Genetics, 0, g.to_mat());
    d
}

/// The DNA entity of a creature (its DnaRef).
fn dna_id(app: &App, creature: Entity) -> Entity {
    app.world().get::<DnaRef>(creature).expect("creature has a DnaRef").0
}

/// Puts a spray sample of the DNA entity `dna` on the 3x3 texels around `pos` (Ground layer). One tick runs
/// first, so the LOD state is built (Startup) and the map sized.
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

/// The LOD settings of the default world: a small world is all zone A, so level 3 covers it.
fn lod_off() -> LodState {
    LodState::build(&LodSettings::default(), WorldSize::V0, &Viewport::default())
}

// ---- D1 -----------------------------------------------------------------------------------------

/// D1: a hand-made Dna with flat age curves; every component equals from_mat of its chain, sex parts applied.
#[test]
fn d1_build_components_equal_their_chains() {
    let mut d = minnow();
    let flat = AgeCurveGene(Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).unwrap()).to_mat();
    for i in 0..5 {
        set_chain(&mut d, ChainKind::AgeCurve, i, flat);
    }
    let mut world = World::new();
    let e = spawn(&mut world, d.clone(), Sex::Male, Vec2::new(4.0, 4.0), 0.0);

    let bio = BioGene::from_mat(&mat_of(&d, ChainKind::Bio, 0));
    let male = MaleGene::from_mat(&mat_of(&d, ChainKind::Male, 0));
    let body = BodyGene::from_mat(&mat_of(&d, ChainKind::Body, 0));
    let vision = VisionGene::from_mat(&mat_of(&d, ChainKind::Vision, 0));
    let rates = StatRatesGene::from_mat(&mat_of(&d, ChainKind::StatRates, 0));
    let start = StartStatsGene::from_mat(&mat_of(&d, ChainKind::StartStats, 0));
    let action = ActionGene::from_mat(&mat_of(&d, ChainKind::ActionRates, 0));
    let starve = StarveCurveGene::from_mat(&mat_of(&d, ChainKind::StarveCurve, 0)).0;

    let b = world.get::<StatsBio>(e).unwrap();
    assert_eq!((b.max_speed, b.metabolism, b.recovery), (bio.max_speed, bio.metabolism, bio.recovery));
    let t = world.get::<Transform2>(e).unwrap();
    assert!((t.size - bio.size * male.size_mul).abs() < 1e-5, "male size is size x size_mul");
    assert_eq!(t.layer, bio.layer);
    let rb = world.get::<RigidBody>(e).unwrap();
    assert_eq!((rb.density, rb.layers), (body.density, body.cover.mask()));
    let dy = world.get::<Dynamic>(e).unwrap();
    assert_eq!((dy.inertia, dy.friction), (body.inertia, body.friction));
    assert_eq!(world.get::<NearSightedVision>(e).unwrap().range, vision.range);
    let sr = world.get::<StatRates>(e).unwrap();
    assert_eq!((sr.health_regen, sr.starve_below, sr.lonely_below), (rates.health_regen, rates.starve_below, rates.lonely_below));
    assert_eq!(sr.starve_curve, starve);
    assert_eq!(world.get::<Stats>(e).unwrap().0, start.to_array());
    let ar = world.get::<ActionRates>(e).unwrap();
    assert_eq!((ar.social_gain, ar.bite_size), (action.social_gain, action.bite_size));
    assert_eq!((ar.spray_social, ar.spray_every), (male.spray_social, male.spray_every));
    assert_eq!(world.get::<Advertisers>(e).unwrap().0.len(), 4);
    assert_eq!(world.get::<NeedCurves>(e).unwrap().0.len(), 7);
    assert_eq!(world.get::<Dangers>(e).unwrap().0.len(), 1);
    assert_eq!(world.get::<VisionTargets>(e).unwrap().0.len(), 1, "the danger's target is registered");
    assert_eq!(world.get::<Species>(e).unwrap().0, SpeciesId(0));
    assert_eq!(*world.get::<Sex>(e).unwrap(), Sex::Male);
    assert!(world.get::<Fertile>(e).is_none(), "males are not fertile");
    assert_eq!(world.get::<Age>(e).unwrap().0, 0.0);
    assert_eq!(world.get::<Render>(e).unwrap().color().a, 255);
}


// ---- D2 -----------------------------------------------------------------------------------------

/// D2: RON -> Dna -> creature -> read_back gives the same chains, bit for bit; every kind round-trips to_mat(from_mat(m)).
#[test]
fn d2_round_trip_is_exact() {
    for (text, sp) in [(MINNOW, 0u16), (CARP, 1), (PIKE, 2)] {
        let d = load(text, sp);
        let mut world = World::new();
        let e = spawn(&mut world, d.clone(), Sex::Female, Vec2::new(5.0, 5.0), 0.0);
        assert_eq!(read_back(&world, e), d, "read_back gives the same chains");

        for c in &d.chains {
            let m = c.value;
            let same = match c.kind {
                ChainKind::Bio => BioGene::from_mat(&m).to_mat() == m,
                ChainKind::Body => BodyGene::from_mat(&m).to_mat() == m,
                ChainKind::Vision => VisionGene::from_mat(&m).to_mat() == m,
                ChainKind::Render => RenderGene::from_mat(&m).to_mat() == m,
                ChainKind::StatRates => StatRatesGene::from_mat(&m).to_mat() == m,
                ChainKind::StartStats => StartStatsGene::from_mat(&m).to_mat() == m,
                ChainKind::StarveCurve => StarveCurveGene::from_mat(&m).to_mat() == m,
                ChainKind::NeedCurve => NeedCurveGene::from_mat(&m).to_mat() == m,
                ChainKind::ActionRates => ActionGene::from_mat(&m).to_mat() == m,
                ChainKind::Advertiser => AdvertiserGene::from_mat(&m).to_mat() == m,
                ChainKind::Danger => DangerGene::from_mat(&m).to_mat() == m,
                ChainKind::Poop => PoopGene::from_mat(&m).to_mat() == m,
                ChainKind::Genetics => GeneticsGene::from_mat(&m).to_mat() == m,
                ChainKind::Male => MaleGene::from_mat(&m).to_mat() == m,
                ChainKind::Female => FemaleGene::from_mat(&m).to_mat() == m,
                ChainKind::Aging => AgingGene::from_mat(&m).to_mat() == m,
                ChainKind::AgeCurve => AgeCurveGene::from_mat(&m).to_mat() == m,
                ChainKind::NeedAi => NeedAiGene::from_mat(&m).to_mat() == m,
            };
            assert!(same, "{:?} tag {} does not round-trip", c.kind, c.tag);
        }
    }
}

// ---- D3 -----------------------------------------------------------------------------------------

/// D3: despawning a creature and a pregnant mother takes their Dna and the fetus with them.
#[test]
fn d3_despawn_takes_dna_and_fetus() {
    let mut world = World::new();
    let solo = spawn(&mut world, minnow(), Sex::Male, Vec2::new(3.0, 3.0), 0.0);
    let mother = spawn(&mut world, minnow(), Sex::Female, Vec2::new(6.0, 6.0), 0.0);
    let fetus = world.spawn((Fetus, Age(-20.0), ChildOf(mother), minnow(), Sex::Female)).id();
    world.entity_mut(mother).insert(Pregnant { fetus });

    let mut gone: Vec<Entity> = Vec::new();
    for owner in [solo, mother] {
        gone.push(world.get::<DnaRef>(owner).unwrap().0);
        gone.push(owner);
    }
    gone.push(fetus);

    world.despawn(solo);
    world.despawn(mother);
    for e in gone {
        assert!(world.get_entity(e).is_err(), "{e:?} should be gone");
    }
}

// ---- D4 -----------------------------------------------------------------------------------------

/// D4: a poop built from the Poop chain carries the chain's size, colour, nutrition and comfort.
#[test]
fn d4_poop_from_prefab_equals_the_poop_chain() {
    let d = minnow();
    let p = PoopGene::from_mat(&mat_of(&d, ChainKind::Poop, 0));
    let mut world = World::new();
    let e = world.spawn(build_poop(&d, Vec2::new(2.0, 2.0))).id();
    let t = world.get::<Transform2>(e).unwrap();
    assert_eq!((t.size, t.layer), (p.size, Layer::Ground));
    assert_eq!(world.get::<Render>(e).unwrap().color(), p.color);
    assert_eq!(world.get::<Edible>(e).unwrap().nutrition, p.nutrition);
    assert_eq!(world.get::<ComfortSource>(e).unwrap().0, p.comfort);
}

// ---- D5 -----------------------------------------------------------------------------------------

/// D5: a bad value names its field; a missing required chain names that chain.
#[test]
fn d5_bad_file_names_the_field() {
    let err = load_species(BROKEN).expect_err("broken file");
    assert_eq!(err.field, "bio.max_speed", "{err}");

    let without_male: String = MINNOW.lines().filter(|l| !l.trim_start().starts_with("male:")).collect::<Vec<_>>().join("\n");
    let err = load_species(&without_male).expect_err("missing male");
    assert_eq!(err.field, "male", "{err}");

    assert!(parse_species(MINNOW).is_ok());
}

// ---- D6 -----------------------------------------------------------------------------------------

/// D6, dna half: a male's spray requests put one sample each on the map; a female, who sends none, adds none.
/// The actions half (which creatures send requests, and when) is in crates/actions/tests/a1_a11.rs.
#[test]
fn d6_dna_half_sprays_become_samples() {
    let mut app = app(5);
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let _female = spawn(app.world_mut(), minnow(), Sex::Female, Vec2::new(14.0, 10.0), 0.0);
    run_ticks(&mut app, 1);
    for _ in 0..3 {
        app.world_mut().write_message(SpawnRequest { kind: SpawnKind::Dna, parent: male, pos, layer: Layer::Ground });
    }
    run_ticks(&mut app, 1);
    let m = metrics(&app);
    assert_eq!(m.sprays, 3, "{m:?}");
    assert_eq!(app.world().resource::<DnaMap>().alive(), 3, "three samples, one per spray");
    assert_eq!(m.samples_alive, 3);
    assert_eq!(m.takes, 0, "no female is in the samples' cells to take one");
}

// ---- D7 -----------------------------------------------------------------------------------------

/// D7: a blind take. One sample on a cell with a male, another fish and two females: exactly one female conceives.
#[test]
fn d7_blind_take_one_sample_one_female() {
    let mut app = app(1);
    let pos = Vec2::new(10.0, 10.0);
    let male = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let _other = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let a = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let b = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let id = dna_id(&app, male);
    put_sample(&mut app, id, pos, 100_000);
    run_ticks(&mut app, 1);
    let pregnant = [a, b].iter().filter(|&&e| app.world().get::<Pregnant>(e).is_some()).count();
    assert_eq!(pregnant, 1, "exactly one female is pregnant");
    assert_eq!(metrics(&app).conceptions, 1);
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "the sample was claimed");
}

// ---- D8 -----------------------------------------------------------------------------------------

/// D8: a pike female takes a minnow sample. The match is below match_min: the sample is gone, rejected = 1, no Pregnant.
#[test]
fn d8_wrong_female_rejects_the_sample() {
    let mut app = app(1);
    let pos = Vec2::new(10.0, 10.0);
    let pike_f = spawn(app.world_mut(), pike(), Sex::Female, pos, 0.0);
    let donor = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let id = dna_id(&app, donor);
    put_sample(&mut app, id, pos, 100_000);
    run_ticks(&mut app, 1);
    assert!(app.world().get::<Pregnant>(pike_f).is_none());
    assert_eq!(app.world().resource::<DnaMap>().alive(), 0, "the sample is gone");
    let m = metrics(&app);
    assert_eq!((m.rejected, m.conceptions), (1, 0));
    assert!(app.world().get::<Fertile>(pike_f).unwrap().ready_in > 0.0, "cooldown / 4");
}

// ---- D9 -----------------------------------------------------------------------------------------

/// D9: the match counts only the optional tagged chains: same keys give 1.0 whatever the values, it is symmetric,
/// one extra optional chain out of n gives n / (n + 1), and the required chains never change the score.
#[test]
fn d9_match_score_counts_optional_keys() {
    let a = keyed(&[(ChainKind::Advertiser, 2), (ChainKind::Advertiser, 3), (ChainKind::Danger, 0)]);
    let mut b = a.clone();
    for c in b.chains.iter_mut() {
        c.value = Mat4::from_diagonal(Vec4::splat(7.0));
    }
    assert_eq!(match_score(&a, &b), 1.0);

    let x = keyed(&[(ChainKind::Advertiser, 2), (ChainKind::Danger, 0)]);
    let y = keyed(&[(ChainKind::Advertiser, 2), (ChainKind::Danger, 0), (ChainKind::Advertiser, 5)]);
    assert_eq!(match_score(&x, &y), match_score(&y, &x), "symmetric");
    assert!((match_score(&x, &y) - 2.0 / 3.0).abs() < 1e-6, "2 shared, 1 extra: n / (n + 1)");

    let plain = keyed(&[]);
    let mut more_required = plain.clone();
    more_required.chains.push(DnaChain { kind: ChainKind::Poop, tag: 0, value: Mat4::ZERO });
    assert_eq!(match_score(&plain, &more_required), 1.0, "required chains never change the score");
}

// ---- D10 ----------------------------------------------------------------------------------------

/// D10: one Dna built as a male and as a female: the male sprays and is not fertile; the female is fertile and does
/// not spray; sizes and colours differ.
#[test]
fn d10_sex_expression() {
    let mut d = minnow();
    let mut f = FemaleGene::from_mat(&mat_of(&d, ChainKind::Female, 0));
    f.size_mul = 1.3;
    set_chain(&mut d, ChainKind::Female, 0, f.to_mat());
    let mut world = World::new();
    let m = spawn(&mut world, d.clone(), Sex::Male, Vec2::new(3.0, 3.0), 0.0);
    let fe = spawn(&mut world, d.clone(), Sex::Female, Vec2::new(6.0, 3.0), 0.0);

    let ma = world.get::<ActionRates>(m).unwrap();
    let fa = world.get::<ActionRates>(fe).unwrap();
    assert!(ma.spray_social > 0.0 && ma.spray_every > 0.0);
    assert!(world.get::<Fertile>(m).is_none());
    assert_eq!((fa.spray_social, fa.spray_every), (0.0, 0.0));
    assert!(world.get::<Fertile>(fe).is_some());
    assert_ne!(world.get::<Transform2>(m).unwrap().size, world.get::<Transform2>(fe).unwrap().size, "sizes differ");
    assert_ne!(world.get::<Render>(m).unwrap().color(), world.get::<Render>(fe).unwrap().color(), "tints differ");
}

// ---- D11 ----------------------------------------------------------------------------------------

fn between(v: f32, a: f32, b: f32) -> bool {
    v >= a.min(b) - 1e-5 && v <= a.max(b) + 1e-5
}

/// A curve chain whose distinct points form a valid curve (x strictly increasing, in range).
fn curve_ok(m: &Mat4) -> bool {
    let f = m.to_cols_array();
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..8 {
        let p = (f[2 * i], f[2 * i + 1]);
        if pts.last().map_or(true, |l| p.0 > l.0) {
            pts.push(p);
        }
    }
    Curve::new(&pts).is_ok()
}

/// D11: anomaly 0: Real elements between the parents, Pick elements equal to one parent, and a chain only one parent
/// has in about half the children. Anomaly 1: some values outside the parents, all inside their bounds, curves valid.
#[test]
fn d11_mix_and_anomaly() {
    let mut mother = with_genetics(minnow(), |g| {
        g.anomaly_chance = 0.0;
        g.new_species_chance = 0.0;
    });
    let mut father = minnow();
    let mut fb = BioGene::from_mat(&mat_of(&father, ChainKind::Bio, 0));
    fb.max_speed = 2.0;
    fb.metabolism = 2.5;
    fb.size = 12.0;
    fb.layer = Layer::Crowd;
    set_chain(&mut father, ChainKind::Bio, 0, fb.to_mat());
    father.chains.push(DnaChain {
        kind: ChainKind::Advertiser,
        tag: 9,
        value: AdvertiserGene { hue: None, val_min: 0, val_max: 0, grey: true, group: None, deltas: vec![], atten: 1.0, full_count: 1, force_at: None }
            .to_mat(),
    });
    father = Dna::new(father.species, father.chains);
    let ma = BioGene::from_mat(&mat_of(&mother, ChainKind::Bio, 0));

    let mut rng = SimRng::from_seed(11);
    let mut reg = SpeciesRegistry::default();
    let mut only_father = 0;
    for _ in 0..1000 {
        let (child, _, _) = mix(&mother, &father, &mut rng, &mut reg);
        let cb = BioGene::from_mat(&mat_of(&child, ChainKind::Bio, 0));
        assert!(between(cb.max_speed, ma.max_speed, fb.max_speed));
        assert!(between(cb.metabolism, ma.metabolism, fb.metabolism));
        assert!(between(cb.size, ma.size, fb.size));
        assert!(cb.layer == Layer::Ground || cb.layer == Layer::Crowd, "a Pick equals one parent");
        if child.get(ChainKind::Advertiser, 9).is_some() {
            only_father += 1;
        }
    }
    let share = only_father as f32 / 1000.0;
    assert!((share - 0.5).abs() < 0.08, "one-parent chain share {share}");

    // Anomaly 1: strong and always on.
    mother = with_genetics(mother, |g| {
        g.anomaly_chance = 1.0;
        g.anomaly_scale = 1.0;
    });
    let mut outside = 0;
    for _ in 0..1000 {
        let (child, _, _) = mix(&mother, &father, &mut rng, &mut reg);
        let cb = BioGene::from_mat(&mat_of(&child, ChainKind::Bio, 0));
        assert!((0.1..=5.0).contains(&cb.max_speed), "max_speed within its bounds");
        assert!((1.0..=60.0).contains(&cb.size), "size within its bounds");
        if !between(cb.max_speed, ma.max_speed, fb.max_speed) {
            outside += 1;
        }
        for t in 0..7 {
            assert!(curve_ok(&mat_of(&child, ChainKind::NeedCurve, t)), "need curve {t} valid");
        }
        for t in 0..5 {
            assert!(curve_ok(&mat_of(&child, ChainKind::AgeCurve, t)), "age curve {t} valid");
        }
        assert!(curve_ok(&mat_of(&child, ChainKind::StarveCurve, 0)), "starve curve valid");
    }
    assert!(outside > 0, "some values fall outside the parents");
}

// ---- D12 ----------------------------------------------------------------------------------------

/// D12: with new_species_chance 1 the child's signature differs from both parents, it is a new species with both
/// parents recorded, and the App sends SpeciesBorn. With chance 0 and the same keys, the mother's species.
#[test]
fn d12_new_species() {
    let mut reg = SpeciesRegistry::default();
    let m_id = reg.add_loaded("minnow", signature(&minnow()));
    let p_id = reg.add_loaded("pike", signature(&pike()));
    let m_sig = signature(&minnow());
    let p_sig = signature(&pike());

    let mut mother = with_genetics(minnow(), |g| {
        g.new_species_chance = 1.0;
        g.anomaly_chance = 0.0;
    });
    mother.species = m_id;
    let mut father = pike();
    father.species = p_id;
    let mut rng = SimRng::from_seed(12);
    let (child, _, created) = mix(&mother, &father, &mut rng, &mut reg);
    assert!(created);
    assert_ne!(signature(&child), m_sig);
    assert_ne!(signature(&child), p_sig);
    assert_eq!(reg.get(child.species).expect("registered").parents, Some((m_id, p_id)));

    let mut quiet = with_genetics(minnow(), |g| {
        g.new_species_chance = 0.0;
        g.anomaly_chance = 0.0;
    });
    quiet.species = m_id;
    let mut same_keys = minnow();
    same_keys.species = p_id;
    let (c2, _, created2) = mix(&quiet, &same_keys, &mut rng, &mut reg);
    assert!(!created2);
    assert_eq!(c2.species, m_id);

    // The App: a conception with chance 1 sends SpeciesBorn. (The App's minnow is species 0.)
    let mut app = app(1);
    let pos = Vec2::new(10.0, 10.0);
    let female = spawn(app.world_mut(), mother.clone(), Sex::Female, pos, 0.0);
    let donor = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let id = dna_id(&app, donor);
    put_sample(&mut app, id, pos, 100_000);
    run_ticks(&mut app, 1);
    let m = metrics(&app);
    assert_eq!(m.new_species, 1, "{m:?}");
    let rec = app.world().resource::<Rec>();
    assert_eq!(rec.species.len(), 1);
    assert_eq!(rec.species[0].mother, female);
    assert_eq!(rec.species[0].parents, (SpeciesId(0), SpeciesId(0)));
    assert_eq!(rec.species[0].species, app.world().resource::<SpeciesRegistry>().iter().last().unwrap().id);
}

// ---- D13 ----------------------------------------------------------------------------------------

/// D13: the fetus starts at Age(-gestation); after gestation s an adult of age 0 is at the mother's position, its Dna
/// is the fetus's, the mother has a cooldown and Born is sent.
#[test]
fn d13_pregnancy_and_birth() {
    let mut app = app(1);
    let pos = Vec2::new(12.0, 8.0);
    let mother = spawn(app.world_mut(), minnow(), Sex::Female, pos, 0.0);
    let donor = spawn(app.world_mut(), minnow(), Sex::Male, pos, 0.0);
    let id = dna_id(&app, donor);
    put_sample(&mut app, id, pos, 1_000_000);
    run_ticks(&mut app, 1);
    let fetus = app.world().get::<Pregnant>(mother).expect("pregnant").fetus;
    let gestation = AgingGene::from_mat(&mat_of(&minnow(), ChainKind::Aging, 0)).gestation;
    let age0 = app.world().get::<Age>(fetus).unwrap().0;
    assert!((age0 - (-gestation + 1.0 / 30.0)).abs() < 1e-4, "starts at -gestation (one tick of ageing)");
    assert!(app.world().get::<Fetus>(fetus).is_some());
    assert_eq!(app.world().get::<ChildOf>(fetus).unwrap().0, mother);
    let fetus_dna = app.world().get::<Dna>(fetus).unwrap().clone();

    // Skip to the last tick of the pregnancy: the next tick ages the fetus past 0 and it is born.
    app.world_mut().get_mut::<Age>(fetus).unwrap().0 = -0.5 / 30.0;
    run_ticks(&mut app, 1);
    assert!(app.world().get::<Pregnant>(mother).is_none());
    assert_eq!(metrics(&app).births, 1);
    let born = app.world().resource::<Rec>().born.clone();
    assert_eq!(born.len(), 1);
    let child = born[0].child;
    assert_eq!(born[0].mother, mother);
    assert!(app.world().get::<Fetus>(fetus).is_none(), "the fetus is now the child's Dna");
    assert_eq!(read_back(app.world(), child), fetus_dna, "the child's Dna is the fetus's");
    assert!(app.world().get::<Age>(child).unwrap().0 < 1.0, "born at age 0");
    // Born in the cell behind the mother, not on her centre.
    let mt = *app.world().get::<Transform2>(mother).unwrap();
    let want = birth_pos(&mt, app.world().resource::<LodState>().world);
    let cp = app.world().get::<Transform2>(child).unwrap().pos;
    assert!(cp.distance(want) < 1e-4, "child at {cp:?}, want {want:?}");
    assert!(ln_core::to_texel(cp) != ln_core::to_texel(mt.pos), "not the mother's own cell");
    assert!(app.world().get::<Fertile>(mother).expect("cooldown").ready_in > 0.0);
}

// ---- D14 ----------------------------------------------------------------------------------------

/// D14: a fourth sample in one cell goes to the overflow list and is still found there; expiry clears every cell it
/// covered, at every level it had.
#[test]
fn d14_overflow_is_found_and_expiry_clears() {
    let st = lod_off();
    let mut world = World::new();
    let donor = world.spawn_empty().id();
    let mut map = DnaMap::new(&st);
    let single = TexRect { x0: 20, y0: 20, x1: 21, y1: 21 };
    for _ in 0..4 {
        map.stamp(&st, donor, single, CollisionLayer::Ground, 1_000).unwrap();
    }
    let stamps: Vec<u64> = map.samples_in(CollisionLayer::Ground, Lod::L3, IVec2::new(20, 20)).map(|s| s.stamp).collect();
    assert_eq!(stamps.len(), 4, "all four samples are found in the cell");
    assert_eq!(map.overflow(), 1, "the fourth sample is in the overflow list");

    let mut map = DnaMap::new(&st);
    let wide = TexRect { x0: 30, y0: 30, x1: 33, y1: 33 };
    map.stamp(&st, donor, wide, CollisionLayer::Ground, 10).unwrap();
    assert_eq!(map.expire(&st, 9), 0);
    assert_eq!(map.expire(&st, 10), 1);
    for x in 30..33 {
        for y in 30..33 {
            assert_eq!(map.samples_in(CollisionLayer::Ground, Lod::L3, IVec2::new(x, y)).count(), 0, "cell ({x},{y}) cleared");
        }
    }
    assert_eq!(map.alive(), 0);
    assert_eq!(map.overflow(), 0);
}

// ---- D15 ----------------------------------------------------------------------------------------

/// D15: aged() at x = 0, 0.5 and 1 equals base x curve(x); in the App, size and speed follow the curves.
#[test]
fn d15_ageing_changes_settings() {
    let size_c = Curve::new(&[(0.0, 0.3), (100.0, 1.0)]).unwrap();
    let speed_c = Curve::new(&[(0.0, 0.8), (50.0, 1.0), (100.0, 0.6)]).unwrap();
    let flat = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).unwrap();
    let a = Aging {
        lifespan: 200.0,
        maturity: 0.0,
        curves: [size_c.clone(), speed_c.clone(), flat.clone(), flat.clone(), flat.clone()],
        base: AgedBase { size: 10.0, max_speed: 2.0, metabolism: 1.0, recovery: 1.0, health_regen: 0.5 },
    };
    for x in [0.0f32, 0.5, 1.0] {
        let v = aged(&a, x * 200.0);
        assert!((v.size - 10.0 * size_c.sample(x * 100.0)).abs() < 1e-5);
        assert!((v.max_speed - 2.0 * speed_c.sample(x * 100.0)).abs() < 1e-5);
    }

    // In the App the creature follows its curves (age sped up so they move).
    let mut d = minnow();
    set_chain(&mut d, ChainKind::AgeCurve, 0, AgeCurveGene(size_c.clone()).to_mat());
    set_chain(&mut d, ChainKind::AgeCurve, 1, AgeCurveGene(speed_c.clone()).to_mat());
    let mut app = app(1);
    app.insert_resource(DnaConfig { take_every_ticks: 1, expire_every_ticks: 30, age_every_ticks: 1, age_speed: 400.0 });
    let c = spawn(app.world_mut(), d.clone(), Sex::Male, Vec2::new(5.0, 5.0), 0.0);
    run_ticks(&mut app, 3);
    let age = app.world().get::<Age>(c).unwrap().0;
    let aging = app.world().get::<Aging>(c).unwrap().clone();
    let v = aged(&aging, age);
    assert!((app.world().get::<Transform2>(c).unwrap().size - v.size).abs() < 1e-4);
    assert!((app.world().get::<StatsBio>(c).unwrap().max_speed - v.max_speed).abs() < 1e-4);
    let base_size = BioGene::from_mat(&mat_of(&d, ChainKind::Bio, 0)).size * MaleGene::from_mat(&mat_of(&d, ChainKind::Male, 0)).size_mul;
    assert!(app.world().get::<Transform2>(c).unwrap().size < base_size, "young creatures are smaller than their adult size");
}

// ---- D16 ----------------------------------------------------------------------------------------

/// D16: past the lifespan, with full stats, the creature is still alive: no Dead, and it keeps its age.
#[test]
fn d16_old_age_never_kills() {
    let mut app = app(1);
    let c = spawn(app.world_mut(), minnow(), Sex::Male, Vec2::new(5.0, 5.0), 0.0);
    let life = app.world().get::<Aging>(c).unwrap().lifespan;
    // Already past its lifespan; 3 ticks of ageing kill nothing.
    app.world_mut().get_mut::<Age>(c).unwrap().0 = life + 1.0;
    run_ticks(&mut app, 3);
    assert!(app.world().get::<Age>(c).unwrap().0 > life, "past the lifespan");
    assert!(app.world().get::<Dead>(c).is_none());
    assert!(app.world().get::<Stats>(c).is_some());
}

// ---- the chain list is complete --------------------------------------------------------------------

#[test]
fn required_list_matches_the_doc() {
    assert_eq!(REQUIRED.len(), 16);
    assert!(REQUIRED.iter().all(|k| !k.is_optional()));
}
