//! A16–A21: hit_factor (pure), an attack and food on the bite map at a level-2 zone (LOD on), a camera move that leaves no
//! old bite, tracking on a coarse level with the actor's own paint left out, and an attack that depends on the target's
//! colour only. Pure calls, or at most 2 frames after set-up, fixed scenes, exact values.

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::{App, FixedUpdate};
use bevy_math::UVec2;

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, Resource};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{texel_centre, ColorMask, Curve, CorePlugin, IVec2, Layer, LayerGroup, Lod, Render, Rgba8, SimRng, Transform2, Vec2, DT};
use lod::{LodSettings, LodState, Viewport};
use maps::{CollisionLayer, ColorMap, Edible, MapStatic, MapsPlugin, NutritionMap, Presence32, TexRect, WorldSize};
use pathfinding::{Path, PathStatus, PathfindingPlugin};
use physics::PhysicsPlugin;
use stats::{Bio, StatKind, StatRates, Stats, StatsPlugin};

use actions::bite::{hit_factor, Bite, Gathered, CRUMBS};
use actions::chain::{ActionChain, Order, Running, Target};
use actions::ids::{ATTACK, EAT};
use actions::io::{ActionInput, FailCode, StepState};
use actions::sub::Sub;
use actions::{ActionRates, ActionSet, ActionsConfig, ActionsPlugin, BiteMap};

const TICK_NS: u64 = 33_333_334;
/// The camera centre (metres) that puts cell 256 at the viewport centre (the 512 x 512 world's middle).
const CAMERA: f32 = 25.65;
const G: Layer = Layer::Ground;
const BIG: WorldSize = WorldSize { w: 512, h: 512 };
/// LOD settings for a 512 world: the screen is 240 x 135 px at zoom 8 and the chunk 16 cells, so the zone windows
/// (A 64, B 128, C 256 cells) are smaller than the world and zone D exists. The same zone order as 1920 x 1080 and 64.
fn lod_settings() -> LodSettings {
    LodSettings {
        enabled: true,
        zoom_min: 8.0,
        zoom_max: 8.0,
        screen_px: UVec2::new(240, 135),
        chunk: 16,
        ..LodSettings::default()
    }
}

// ---- A16: the hit factor ------------------------------------------------------------------------

/// A16: hit_factor matches its formula, for the six rows of the table in 3.3 (exact values, 1e-4).
#[test]
fn a16_hit_factor_matches_its_formula() {
    // (presence, cells per texel squared, bite side, exact value). Level 2 has 4 cells per texel, level 0 has 64.
    let rows: [(u8, u32, u8, f32); 6] = [
        (15, 1, 1, 1.0),                 // level 3, in the open
        (5, 1, 1, 5.0 / 15.0),           // level 3, under weed (hide 0.7 gives presence 5)
        (15, 4, 1, 0.25),                // level 2, 2 x 2 minnow fills the texel: 1 of its 4 cells bitten
        (1, 64, 3, 1.0),                 // level 0, one 2 x 2 minnow, 3 x 3 bite: all of its cells bitten
        (1, 64, 1, 15.0 / 64.0),         // level 0, one 2 x 2 minnow, 1 x 1 bite
        (15, 64, 3, 9.0 / 64.0),         // level 0, a texel full of minnows, 3 x 3 bite
    ];
    for (p, n2, size, want) in rows {
        let got = hit_factor(p, n2, size);
        assert!((got - want).abs() < 1e-4, "p {p} n2 {n2} size {size}: {got} vs {want}");
    }
    assert_eq!(hit_factor(0, 4, 3), 0.0, "no presence, no hit");
}

// ---- shared helpers for the App tests -----------------------------------------------------------

#[derive(Resource, Default)]
struct Inject(Vec<(Entity, Bite)>);

/// After Run, before Stamp: sets the biter's own bite and sends it.
fn inject(mut inj: ResMut<Inject>, gathered: Res<Gathered>, mut q: Query<&mut ActionChain>) {
    for (who, b) in inj.0.drain(..) {
        if let Ok(mut c) = q.get_mut(who) {
            c.my_bite = Some(b);
        }
        gathered.bites.scope(|v| v.push(b));
    }
}

fn zero_rates() -> StatRates {
    StatRates {
        safety_recover: 0.0,
        social_decay: 0.0,
        toilet_fill: 0.0,
        toilet_per_bite: 0.0,
        health_regen: 0.0,
        starve_below: 0.0,
        starve_curve: Curve::linear(),
        lonely_below: 0.0,
        lonely_health_loss: 0.0,
    }
}

fn quiet_actions() -> ActionRates {
    ActionRates {
        satiety_move: 0.0,
        energy_move: 0.0,
        idle_satiety: 0.0,
        idle_energy: 0.0,
        sleep_satiety: 0.0,
        bite_energy: 0.0,
        bite_toilet: 0.0,
        poop_energy: 0.0,
        ..ActionRates::default()
    }
}

/// An App with LOD on: maps' layout (zoom 8, the 1920 x 1080 screen), the camera at `centre` metres.
fn app_on(ws: WorldSize, centre: f32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 5 })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: 15,
            comfort_offset: 0,
            lod: lod_settings(),
            ..MapsPlugin::default()
        })
        .add_plugins(PhysicsPlugin::default())
        .add_plugins(PathfindingPlugin)
        .add_plugins(StatsPlugin)
        .add_plugins(ActionsPlugin)
        .insert_resource(Viewport { centre: Vec2::splat(centre), size_m: Vec2::ZERO, zoom: 8.0 })
        .init_resource::<Inject>()
        .add_systems(FixedUpdate, inject.after(ActionSet::Run).before(ActionSet::Stamp))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// A creature: its stats in StatKind order, and a static body (it does not move).
fn creature(app: &mut App, pos: Vec2, size: f32, stats: [f32; 7]) -> Entity {
    let id = app
        .world_mut()
        .spawn((
            Transform2 { pos, size, layer: G, rot: 0.0 },
            Render::new(Rgba8::rgb(200, 60, 60)),
            Stats(stats),
            Bio { max_speed: 1.0, metabolism: 1.0, recovery: 1.0 },
            zero_rates(),
            quiet_actions(),
            MapStatic,
        ))
        .id();
    for _ in 0..3 {
        if app.world().get::<ActionChain>(id).is_some() {

            break;
        }
        app.update();
    }
    id
}

fn stat(app: &App, e: Entity, k: StatKind) -> f32 {
    app.world().get::<Stats>(e).expect("no Stats").get(k)
}

/// Puts a hand-built running action on the chain, at its first step.
fn set_running(app: &mut App, e: Entity, o: Order, sub: Sub) {
    let mut steps = ArrayVec::new();
    steps.push(sub);
    app.world_mut().get_mut::<ActionChain>(e).expect("no ActionChain").current = Some(Running { order: o, steps, cursor: 0, in_step: 0.0, ticks: 0 });
}

/// The centre of a cell, in metres.
fn at_cell(x: i32, y: i32) -> Vec2 {
    texel_centre(IVec2::new(x, y))
}

// ---- A17: an attack is written and felt at the cell's hi level ----------------------------------

/// A17: App, 1 tick. A 1-cell prey in zone B (level 2) fills a quarter of its texel: presence ceil(15 / 4) = 4. An attack
/// on its colour, set at its Bite step, stamps bite_power x hit_factor on that level-2 texel; level 3 has no value there.
/// The prey lies wholly in the texel, so its Health falls by exactly that; the attacker loses none.
#[test]
fn a17_attack_bite_is_written_and_felt_at_the_hi_level() {
    let mut app = app_on(BIG, CAMERA);
    let cell = IVec2::new(296, 256);
    let colour = Rgba8::rgb(40, 200, 240);
    let prey = creature(&mut app, texel_centre(cell), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    // Not a MapStatic: those are rocks, drawn grey in the colour map.
    app.world_mut().entity_mut(prey).remove::<MapStatic>().insert(Render::new(colour));
    let pike = creature(&mut app, at_cell(293, 256), 3.0, [20.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    app.world_mut().entity_mut(pike).insert(ActionRates { bite_power: 20.0, bite_size: 1, ..quiet_actions() });
    let aim = Order { action: ATTACK, target: Some(Target { pos: texel_centre(cell), layer: G, mask: ColorMask::of(colour) }) };
    set_running(&mut app, pike, aim, Sub::Bite { bites_left: 3, done: 0, next_in: 0.0, attack: true });
    app.update();

    assert_eq!(app.world().resource::<LodState>().hi_at(cell), Lod::L2, "the prey is in zone B");
    // m = 4 / 15 x 4 cells, the bite covers 1 cell: 1 / m = 0.9375.
    let hurt = 20.0 * 0.9375;
    let map = app.world().resource::<BiteMap>();
    let v = *map.hurt[0].texel_ref(Lod::L2, Lod::L2.texel_of(cell));
    assert!((v - hurt).abs() < 1e-3, "level-2 texel: {v}, expected {hurt}");
    assert!(map.hurt[0].level(Lod::L3).iter().all(|&v| v == 0.0), "no level-3 value");
    let hp = stat(&app, prey, StatKind::Health);
    assert!((hp - (100.0 - hurt)).abs() < 1e-3, "prey Health: {hp}");
    assert_eq!(stat(&app, pike, StatKind::Health), 100.0, "the attacker loses none");
}

// ---- A18: food is conserved at every level, and an Eat bite hurts nobody -----------------------

/// A18: App, 1 tick, injected Eat bites (power 6, 3 x 3, hurt 0). One in zone D (level 0), one across the zone A/B
/// border. The actor's gain equals the food's loss (1e-4) and is at most the power. A creature in the same texel
/// keeps its Health.
#[test]
fn a18_food_is_conserved_at_every_level_and_eat_hurts_nobody() {
    let mut app = app_on(BIG, CAMERA);
    // Zone D: cell (100, 100) is outside windows B and C (156 cells from the camera), so its texel is level 0.
    let food_d = app.world_mut().spawn((Transform2 { pos: at_cell(100, 100), size: 1.0, layer: G, rot: 0.0 }, Edible { nutrition: 10.0 })).id();
    let actor_d = creature(&mut app, at_cell(103, 100), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    let bystander = creature(&mut app, at_cell(97, 97), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    // The border: cell 224 is the first of zone A; cell 223 is zone B.
    let food_ab = app.world_mut().spawn((Transform2 { pos: at_cell(224, 256), size: 1.0, layer: G, rot: 0.0 }, Edible { nutrition: 10.0 })).id();
    let actor_ab = creature(&mut app, at_cell(223, 256), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    let eat = |cell: IVec2| Bite { cell, layer: CollisionLayer::Ground, size: 3, power: 6.0, hurt: 0.0 };
    {
        let mut inj = app.world_mut().resource_mut::<Inject>();
        inj.0.push((actor_d, eat(IVec2::new(100, 100))));
        inj.0.push((actor_ab, eat(IVec2::new(224, 256))));
    }
    let sat0 = (stat(&app, actor_d, StatKind::Satiety), stat(&app, actor_ab, StatKind::Satiety));
    let hp0 = stat(&app, bystander, StatKind::Health);
    app.update();

    for (actor, food, before) in [(actor_d, food_d, sat0.0), (actor_ab, food_ab, sat0.1)] {
        let gained = stat(&app, actor, StatKind::Satiety) - before;
        let lost = 10.0 - app.world().get::<Edible>(food).unwrap().nutrition;
        assert!((gained - lost).abs() < 1e-4, "food {food:?}: gained {gained}, lost {lost}");
        assert!(gained > 0.0 && gained <= 6.0 + 1e-4, "gained {gained} at most the power");
    }
    assert_eq!(stat(&app, bystander, StatKind::Health), hp0, "an Eat bite hurts nobody");
    assert_eq!(stat(&app, actor_d, StatKind::Health), 100.0, "the actor is not hurt by its own bite");
}

// ---- A19: no old bite survives a camera move ----------------------------------------------------

/// A19: App, 2 ticks. A bite just inside zone A; then the camera moves so the cell is in zone B. Every texel of hurt and
/// want, at every level, is 0 after the second tick (the first tick did stamp it).
#[test]
fn a19_no_old_bite_survives_a_camera_move() {
    let mut app = app_on(BIG, CAMERA);
    app.update();
    let cell = IVec2::new(256, 256);
    let b = Bite { cell, layer: CollisionLayer::Ground, size: 3, power: 6.0, hurt: 6.0 };
    app.world().resource::<Gathered>().bites.scope(|v| v.push(b));
    app.update();
    let stamped = *app.world().resource::<BiteMap>().hurt[0].texel_ref(Lod::L3, cell);
    assert!(stamped > 0.0, "the bite was stamped in zone A");

    // Move the camera 30 m east: the cell's finest level is now 2.
    app.world_mut().resource_mut::<Viewport>().centre = Vec2::new(CAMERA + 5.0, CAMERA);
    app.update();
    assert_eq!(app.world().resource::<LodState>().hi_at(cell), Lod::L2, "the cell left zone A");
    let map = app.world().resource::<BiteMap>();
    for c in 0..2 {
        for k in Lod::ALL {
            assert!(map.hurt[c].level(k).iter().all(|&v| v == 0.0), "hurt layer {c} level {k:?} not clear");
            assert!(map.want[c].level(k).iter().all(|&v| v == 0.0), "want layer {c} level {k:?} not clear");
        }
    }
    assert!(map.dirty.is_empty());
}

// ---- A20: tracking on a coarse level, the actor's own paint left out ----------------------------

/// Tracking an LOD-on target in zone D (cell (100, 100), level 0). The prey's colour sits in the level-0 texel next to the
/// target's: the target moves to that texel's centre cell. With only the actor's own paint of that colour there (its
/// footprint covering the texel, the same bucket), the target stays.
#[test]
fn a20_tracking_works_on_a_coarse_level_and_ignores_own_paint() {
    let prey = Rgba8::rgb(40, 200, 240);
    let mask = ColorMask::of(prey);
    let bucket = mask.iter().next().expect("one bucket");
    let fx = Fx::new(BIG, true, CAMERA);
    let path = empty_path();
    let target = Target { pos: at_cell(100, 100), layer: G, mask };
    // The next texel east: cells 104..112 x 96..104 (level 0 texel (13, 12)), centre cell (108, 100).
    let mut p = Presence32::default();
    p.add(bucket, 15);
    let mut fx = fx;
    *fx.color.layers[0].texel_mut(Lod::L0, IVec2::new(13, 12)) = p;

    // Another creature's view: its own footprint is far away, so the colour is someone else's.
    let far = TexRect { x0: 1000, y0: 1000, x1: 1003, y1: 1003 };
    let o = fx.input(&path, at_cell(100, 100), Some(target), true, far, None);
    let mut out = actions::io::ActionOutput::default();
    let p_track = actions::io::tracked(&o, &mut out);
    assert_eq!(p_track, Some(at_cell(108, 100)), "the target moves to the centre of the level-0 texel");
    assert_eq!(out.track_to, Some(at_cell(108, 100)));

    // The actor's own paint: its footprint is that texel (64 cells, presence 15 of the same bucket).
    let own = TexRect { x0: 104, y0: 96, x1: 112, y1: 104 };
    let o = fx.input(&path, at_cell(100, 100), Some(target), true, own, Some((LayerGroup::Lower, bucket)));
    let mut out = actions::io::ActionOutput::default();
    let p_stay = actions::io::tracked(&o, &mut out);
    assert_eq!(p_stay, Some(at_cell(100, 100)), "the target stays");
    assert_eq!(out.track_to, None);
}

// ---- A21: an attack depends on the target's colour only -----------------------------------------

/// The update of one attack bite (done 1, 2 bites left, next bite in 0.5 s) on `target`.
fn attack_update(fx: &Fx, target: Target, track_due: bool) -> actions::io::ActionOutput {
    let path = empty_path();
    let mut s = Sub::Bite { bites_left: 2, done: 1, next_in: 0.5, attack: true };
    let o = fx.input(&path, target.pos, Some(target), track_due, TexRect::default(), None);
    s.update(&o, &mut SimRng::from_seed(0))
}

/// A21: pure. One bite of an attack already made, with 2 bites left; the target's colour decides the state.
/// Colour still on the cell (with another colour and food there): Running. Colour one cell away, not a tracking tick:
/// the target moves and the state is Running. Colour nowhere near: Success, with Eat next.
#[test]
fn a21_an_attack_depends_on_the_targets_colour_only() {
    let prey = Rgba8::rgb(40, 200, 240);
    let other = Rgba8::rgb(200, 60, 60);
    let mask = ColorMask::of(prey);
    let bucket = mask.iter().next().expect("one bucket");
    let other_bucket = ColorMask::of(other).iter().next().expect("one bucket");
    let here = IVec2::new(10, 10);
    let target = Target { pos: texel_centre(here), layer: G, mask };

    // Case 1: the prey's colour is on the cell, with another colour and food beside it.
    let mut fx = Fx::new(WorldSize::V0, false, 0.0);
    let mut p = Presence32::default();
    p.add(bucket, 15);
    p.add(other_bucket, 15);
    *fx.color.layers[0].texel_mut(Lod::L3, here) = p;
    *fx.food.layers[0].texel_mut(Lod::L3, here) = 5.0;
    let o = attack_update(&fx, target, false);
    assert_eq!(o.state, StepState::Running, "colour still here: Running");
    assert!(o.bite.is_none(), "no bite within the interval");

    // Case 2: the colour is gone from the cell and one cell east. Not a tracking tick: the target moves, Running.
    let mut fx = Fx::new(WorldSize::V0, false, 0.0);
    let mut p = Presence32::default();
    p.add(bucket, 15);
    *fx.color.layers[0].texel_mut(Lod::L3, IVec2::new(11, 10)) = p;
    let o = attack_update(&fx, target, false);
    assert_eq!(o.state, StepState::Running, "the attack follows its prey");
    assert_eq!(o.track_to, Some(texel_centre(IVec2::new(11, 10))));

    // Case 3: the colour is nowhere near: Success, Eat next on the cell.
    let mut fx = Fx::new(WorldSize::V0, false, 0.0);
    let mut p = Presence32::default();
    p.add(bucket, 15);
    *fx.color.layers[0].texel_mut(Lod::L3, IVec2::new(200, 100)) = p;
    let o = attack_update(&fx, target, false);
    assert_eq!(o.state, StepState::Success);
    assert_eq!(o.next.map(|n| n.action), Some(EAT));
    assert_eq!(o.next.and_then(|n| n.target).map(|t| t.pos), Some(texel_centre(here)));
}

// ---- A22: the meal after a kill is on the lower layer --------------------------------------------

/// A22: pure. A corpse sinks to Ground, so an Attack on prey of the higher layer hands over an Eat aimed at Ground, on the
/// same cell and without a colour.
#[test]
fn a22_eat_after_a_kill_aims_at_the_lower_layer() {
    let fx = Fx::new(WorldSize::V0, false, 0.0);
    let pos = texel_centre(IVec2::new(10, 10));
    let target = Target { pos, layer: Layer::Crowd, mask: ColorMask::of(Rgba8::rgb(40, 200, 240)) };
    let o = attack_update(&fx, target, false);
    assert_eq!(o.state, StepState::Success);
    let next = o.next.expect("an order comes next");
    assert_eq!(next.action, EAT);
    assert_eq!(next.target, Some(Target { pos, layer: Layer::Ground, mask: ColorMask::EMPTY }));
}

// ---- A23, A24: when a bite step ends --------------------------------------------------------------

/// A23: pure. Prey just out of reach (edge + reach + 0.5 m) is followed: Running, towards it at full speed, no bite. After
/// step_time.bite seconds without a bite, or beyond track_radius: Unreachable.
#[test]
fn a23_an_attack_follows_prey_that_slips_out_of_reach() {
    let mut fx = Fx::new(WorldSize::V0, false, 0.0);
    let prey = Rgba8::rgb(40, 200, 240);
    let here = IVec2::new(40, 40);
    let mut p = Presence32::default();
    p.add(ColorMask::of(prey).iter().next().expect("one bucket"), 15);
    *fx.color.layers[0].texel_mut(Lod::L3, here) = p;
    let target = Target { pos: texel_centre(here), layer: G, mask: ColorMask::of(prey) };
    let path = empty_path();
    let reach = actions::io::edge_m(1.0) + fx.cfg.reach;
    let update = |gap: f32, next_in: f32| {
        let mut s = Sub::Bite { bites_left: 5, done: 1, next_in, attack: true };
        let i = fx.input(&path, target.pos + Vec2::new(reach + gap, 0.0), Some(target), false, TexRect::default(), None);
        s.update(&i, &mut SimRng::from_seed(0))
    };
    let o = update(0.5, 0.0);
    assert_eq!(o.state, StepState::Running);
    assert!(o.bite.is_none(), "too far to bite");
    assert_eq!(o.move_to.map(|m| (m.target, m.speed)), Some((target.pos, fx.bio.max_speed)));
    assert_eq!(update(0.5, -fx.cfg.step_time.bite).state, StepState::Fail(FailCode::Unreachable), "no bite for too long");
    assert_eq!(update(fx.cfg.track_radius + 0.1, 0.0).state, StepState::Fail(FailCode::Unreachable), "too far to follow");
}

/// A24: time never ends a bite step with a success. App, 1 tick: an attack on living prey and an Eat on food are both past
/// step_time.bite and still run. Pure: an Eat with food left and no bites left fails; with no food left it succeeds.
#[test]
fn a24_a_bite_step_succeeds_only_when_the_target_is_used_up() {
    let mut app = app_on(BIG, CAMERA);
    let colour = Rgba8::rgb(40, 200, 240);
    let cell = IVec2::new(256, 256);
    let prey = creature(&mut app, texel_centre(cell), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    app.world_mut().entity_mut(prey).remove::<MapStatic>().insert(Render::new(colour));
    app.world_mut().spawn((Transform2 { pos: at_cell(256, 272), size: 1.0, layer: G, rot: 0.0 }, Edible { nutrition: 100.0 }));
    let hunter = creature(&mut app, at_cell(253, 256), 3.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    let eater = creature(&mut app, at_cell(253, 272), 3.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
    let bite = |attack| Sub::Bite { bites_left: 100, done: 1, next_in: 0.5, attack };
    set_running(&mut app, hunter, Order { action: ATTACK, target: Some(Target { pos: texel_centre(cell), layer: G, mask: ColorMask::of(colour) }) }, bite(true));
    set_running(&mut app, eater, Order { action: EAT, target: Some(Target { pos: at_cell(256, 272), layer: G, mask: ColorMask::EMPTY }) }, bite(false));
    let limit = app.world().resource::<ActionsConfig>().step_time.bite;
    for e in [hunter, eater] {
        app.world_mut().get_mut::<ActionChain>(e).unwrap().current.as_mut().unwrap().in_step = limit;
    }
    app.update();
    for (e, action) in [(hunter, ATTACK), (eater, EAT)] {
        assert_eq!(app.world().get::<ActionChain>(e).unwrap().current_action(), Some(action), "still running");
    }

    let mut fx = Fx::new(WorldSize::V0, false, 0.0);
    let here = IVec2::new(10, 10);
    let target = Target { pos: texel_centre(here), layer: G, mask: ColorMask::EMPTY };
    let path = empty_path();
    let eat = |fx: &Fx| Sub::Bite { bites_left: 0, done: 5, next_in: 0.5, attack: false }.update(&fx.input(&path, target.pos, Some(target), false, TexRect::default(), None), &mut SimRng::from_seed(0)).state;
    assert_eq!(eat(&fx), StepState::Success, "no food left");
    *fx.food.layers[0].texel_mut(Lod::L3, here) = 5.0;
    assert_eq!(eat(&fx), StepState::Fail(FailCode::Timeout), "food left");
}

/// A25: App, 1 tick, injected Eat bites (power 6, one cell) on 1-cell foods. One left with less than CRUMBS is used up and
/// despawned; one left with more keeps the rest.
#[test]
fn a25_crumbs_are_used_up() {
    let mut app = app_on(BIG, CAMERA);
    let cells = [IVec2::new(256, 256), IVec2::new(256, 272)];

    let left = [CRUMBS * 0.5, CRUMBS * 2.0];
    let foods = [0, 1].map(|k| app.world_mut().spawn((Transform2 { pos: texel_centre(cells[k]), size: 1.0, layer: G, rot: 0.0 }, Edible { nutrition: 6.0 + left[k] })).id());
    for c in cells {
        let eater = creature(&mut app, at_cell(c.x - 3, c.y), 1.0, [50.0, 50.0, 50.0, 100.0, 50.0, 50.0, 0.0]);
        app.world_mut().resource_mut::<Inject>().0.push((eater, Bite { cell: c, layer: CollisionLayer::Ground, size: 1, power: 6.0, hurt: 0.0 }));
    }
    app.update();
    assert!(app.world().get_entity(foods[0]).is_err(), "crumbs: despawned");
    let rest = app.world().get::<Edible>(foods[1]).expect("still food").nutrition;
    assert!((rest - left[1]).abs() < 1e-4, "{rest}");
}

// ---- the pure fixture ---------------------------------------------------------------------------

fn empty_path() -> Path {
    Path { nodes: ArrayVec::new(), cursor: 0, status: PathStatus::Arrived, goal: Vec2::ZERO, partial: false, lod: Lod::L3 }
}

/// Everything a hand-built ActionInput borrows.
struct Fx {
    st: LodState,
    food: NutritionMap,
    color: ColorMap,
    stats: Stats,
    bio: Bio,
    rates: ActionRates,
    cfg: ActionsConfig,
    ws: WorldSize,
}

impl Fx {
    /// LOD on (maps' layout, zoom 8, the camera at `centre` metres) or off.
    fn new(ws: WorldSize, lod: bool, centre: f32) -> Self {
        let settings = LodSettings { enabled: lod, ..lod_settings() };
        let vp = Viewport { centre: Vec2::splat(centre), size_m: Vec2::ZERO, zoom: 8.0 };
        let st = LodState::build(&settings, ws, &vp);
        Self {
            food: NutritionMap::new(&st),
            color: ColorMap::new(&st),
            st,
            stats: Stats([50.0; 7]),
            bio: Bio { max_speed: 1.0, metabolism: 1.0, recovery: 1.0 },
            rates: ActionRates::default(),
            cfg: ActionsConfig::default(),
            ws,
        }
    }

    fn input<'a>(
        &'a self,
        path: &'a Path,
        pos: Vec2,
        target: Option<Target>,
        track_due: bool,
        own: TexRect,
        own_colour: Option<(LayerGroup, u8)>,
    ) -> ActionInput<'a> {
        ActionInput {
            me: Entity::from_raw_u32(1).expect("entity"),
            pos,
            size: 1.0,
            layer: G,
            target,
            stats: &self.stats,
            bio: &self.bio,
            rates: &self.rates,
            cfg: &self.cfg,
            in_step: DT,
            cancel: false,
            track_due,
            path,
            food: &self.food,
            color: &self.color,
            st: &self.st,
            world: self.ws,
            own,
            own_colour,
        }
    }
}
