//! N1-N8. N1 and N2 add maps and vision so the hit comes from a real scan (two ticks: the first attaches the
//! colours, the second scans and scores). N3-N8 are unit tests on the pure functions or hand-written
//! VisionResult and Stats. Time via ManualDuration at one tick per update; every: 1 except N6.

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{
    texel_centre, ActionId, ColorRange, Curve, CorePlugin, Decision, HueSpan, IVec2, Layer, LayerGroup, Render,
    Rgba8, SimRng, SimTick, Transform2, Vec2, VisionHit, VisionResult,
};
use maps::{MapsPlugin, WorldSize};
use needs::{
    decide, find_hit, score, stat_weight, urgency, wander_score, Advertiser, Advertisers, LookFor, NeedCurves, Seen,
    NeedsConfig, NeedsMetrics, NeedsPlugin, NeedsState,
};
use stats::{StatKind, Stats};
use vision::{Groups, NearSightedVision, VisionConfig, VisionPlugin, VisionTargets};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 3;

// Action ids (opaque to needs; these tests give them meaning).
const EAT: ActionId = ActionId(1);
const SOCIALIZE: ActionId = ActionId(2);
const SLEEP: ActionId = ActionId(3);
const FLEE: ActionId = ActionId(4);
const REST: ActionId = ActionId(5);

const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const PIKE: Rgba8 = Rgba8::rgb(200, 60, 60);
const MINNOW: Rgba8 = Rgba8::rgb(200, 200, 40);

fn green() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 400, max: 620 }), val_min: 40, val_max: 255, include_grey: false }
}
fn blue() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 900, max: 1100 }), val_min: 40, val_max: 255, include_grey: false }
}
/// Wraps through 0: hues 1450..1535 and 0..120.
fn red() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 1450, max: 120 }), val_min: 40, val_max: 255, include_grey: false }
}
fn brown() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 60, max: 200 }), val_min: 60, val_max: 200, include_grey: false }
}

/// Falling stats use the square curve; Toilet a rising one (approximately (v/100)^2, 100 -> 1).
/// Every stat, Toilet included, falls: the square curve (100 = satisfied).
fn curves() -> NeedCurves {
    NeedCurves(std::array::from_fn(|_| Curve::square()))
}

/// Satiety, Energy, Safety, Health, Comfort, Social, Toilet.
fn content() -> [f32; 7] {
    [100.0; 7]
}

fn with(mut v: [f32; 7], k: StatKind, x: f32) -> [f32; 7] {
    v[k.index()] = x;
    v
}

fn adv(look: Option<(ColorRange, LayerGroup)>, action: ActionId, deltas: &[(StatKind, f32)], atten: f32, full: u16, force: Option<f32>) -> Advertiser {
    Advertiser {
        look_for: look.map(|(color, group)| LookFor { color, group }),
        action,
        deltas: deltas.iter().copied().collect::<ArrayVec<_, 3>>(),
        atten,
        full_count: full,
        force_at: force,
    }
}

fn eat(full: u16) -> Advertiser {
    adv(Some((green(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, 40.0), (StatKind::Toilet, 5.0)], 10.0, full, None)
}

fn ads(list: Vec<Advertiser>) -> Advertisers {
    Advertisers(list.into_iter().collect())
}

fn hit(count: u32, dist: f32) -> VisionHit {
    VisionHit { count: count as f32, nearest: Some(IVec2::new(1, 1)), dist, lod: ln_core::Lod::L3 }
}

fn seen(hits: &[VisionHit]) -> VisionResult {
    VisionResult { hits: hits.iter().copied().collect(), scanned: 0, tick: 0 }
}

/// The near result alone (no long-range vision).
fn sn(v: &VisionResult) -> Seen<'_> {
    Seen { near: v, long: None }
}

/// Targets as attach would build them, in the order given.
fn targets(list: &[(ColorRange, LayerGroup)]) -> VisionTargets {
    VisionTargets(
        list.iter()
            .map(|(c, g)| vision::VisionTarget { mask: c.to_mask(), group: *g })
            .collect(),
    )
}

fn cfg() -> NeedsConfig {
    NeedsConfig::default()
}

// ---- ECS helpers ----------------------------------------------------------------------------------

fn app(every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(VisionPlugin)
        .add_plugins(NeedsPlugin)
        .insert_resource(VisionConfig { every: 1, long_every: 30 })
        .insert_resource(NeedsConfig { every, ..NeedsConfig::default() })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// Headless: core and needs only. The N6 tests hand-write VisionResult.
fn bare_app(every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(NeedsPlugin)
        .insert_resource(NeedsConfig { every, ..NeedsConfig::default() })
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

fn texel_pos(x: i32, y: i32) -> Vec2 {
    texel_centre(IVec2::new(x, y))
}

fn body(app: &mut App, x: i32, y: i32, size: f32, layer: Layer, colour: Rgba8) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos: texel_pos(x, y), size, layer, rot: 0.0 }, Render::new(colour)))
        .id()
}

fn decision(app: &App, e: Entity) -> Decision {
    *app.world().get::<Decision>(e).expect("no Decision")
}

fn state(app: &App, e: Entity) -> NeedsState {
    *app.world().get::<NeedsState>(e).expect("no NeedsState")
}

// ---- N1 Hungry ------------------------------------------------------------------------------------

#[test]
fn n1_hungry_eats_the_algae_blob() {
    let mut app = app(1);
    let blob = body(&mut app, 148, 80, 3.0, Layer::Ground, ALGAE);
    let minnow = app
        .world_mut()
        .spawn((
            Transform2 { pos: texel_pos(128, 80), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(MINNOW),
            NearSightedVision { range: 30, groups: Groups::Both },
            Stats(with(content(), StatKind::Satiety, 15.0)),
            curves(),
            ads(vec![eat(12), adv(Some((blue(), LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, 40.0)], 10.0, 12, None)]),
        ))
        .id();
    // Tick 1 attaches the colours; tick 2 scans and scores.
    run_ticks(&mut app, 2);
    let d = decision(&app, minnow);
    assert_eq!(d.action, EAT, "decision: {d:?}");
    let blob_at = app.world().get::<Transform2>(blob).unwrap().pos;
    assert!(d.target.distance(blob_at) < 0.3, "target {:?} not inside the blob at {:?}", d.target, blob_at);
    assert_eq!(d.target_layer, Layer::Ground);
    assert!(d.score > 0.0 && d.score <= 1.0);
}

// ---- N2 Danger first ------------------------------------------------------------------------------

#[test]
fn n2_danger_first_flees_the_pike() {
    let mut app = app(1);
    body(&mut app, 148, 80, 3.0, Layer::Ground, ALGAE);
    let pike = body(&mut app, 108, 80, 3.0, Layer::Crowd, PIKE);
    let minnow = app
        .world_mut()
        .spawn((
            Transform2 { pos: texel_pos(128, 80), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(MINNOW),
            NearSightedVision { range: 30, groups: Groups::Both },
            // Safety 30, as the stats crate would set it after a predator's approach.
            Stats(with(with(content(), StatKind::Satiety, 15.0), StatKind::Safety, 30.0)),
            curves(),
            ads(vec![
                eat(12),
                adv(Some((red(), LayerGroup::Higher)), FLEE, &[(StatKind::Safety, 60.0)], 10.0, 6, None),
            ]),
        ))
        .id();
    run_ticks(&mut app, 2);
    let d = decision(&app, minnow);
    assert_eq!(d.action, FLEE, "decision: {d:?}");
    let pike_at = app.world().get::<Transform2>(pike).unwrap().pos;
    assert!(d.target.distance(pike_at) < 0.3, "target {:?} not at the pike {:?}", d.target, pike_at);

    // Unit part: with the same stats and sight, Flee outscores Eat.
    let s = Stats(with(with(content(), StatKind::Satiety, 15.0), StatKind::Safety, 30.0));
    let c = curves();
    let flee_w = score(&adv(Some((red(), LayerGroup::Higher)), FLEE, &[(StatKind::Safety, 60.0)], 10.0, 6, None), Some(&hit(9, 1.8)), &s, &c);
    let eat_w = score(&eat(12), Some(&hit(9, 1.85)), &s, &c);
    assert!(flee_w > eat_w, "flee {flee_w} should beat eat {eat_w}");
}

// ---- N3 Content -----------------------------------------------------------------------------------

#[test]
fn n3_content_wanders_at_own_position() {
    let c = curves();
    let s = Stats(content());
    let list = vec![
        eat(12),
        adv(Some((blue(), LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, 40.0)], 10.0, 12, None),
        adv(Some((brown(), LayerGroup::Lower)), REST, &[(StatKind::Energy, 50.0)], 10.0, 12, None),
        adv(None, SLEEP, &[(StatKind::Energy, 60.0)], 0.0, 0, Some(0.9)),
        adv(None, ActionId(6), &[(StatKind::Toilet, 100.0)], 0.0, 0, Some(0.95)),
    ];
    let ads = ads(list);
    let t = targets(&[(green(), LayerGroup::Lower), (blue(), LayerGroup::Lower), (brown(), LayerGroup::Lower)]);
    let v = seen(&[hit(50, 1.0), hit(50, 1.0), hit(50, 1.0)]);
    for a in ads.0.iter() {
        let h = a.look_for.as_ref().and_then(|lf| find_hit(lf.color.to_mask(), lf.group, &t, sn(&v)).map(|x| x.0));
        let w = score(a, h, &s, &c);
        assert!(w < cfg().idle_threshold, "{:?} scores {w}", a.action);
    }
    let pos = Vec2::new(3.2, 4.7);
    let d = decide(&ads, &t, sn(&v), &s, &c, ActionId::WANDER, pos, &cfg());
    assert_eq!(d.action, ActionId::WANDER, "decision: {d:?}");
    assert_eq!(d.target, pos);
}

// ---- N12 Wander advertises every need a little ----------------------------------------------------------

/// N12: Wander scores wander_share × the highest urgency of the seven stats (0 for a content creature). Pure.
#[test]
fn n12_wander_scores_share_of_the_top_urgency() {
    let c = curves();
    assert_eq!(wander_score(&Stats(content()), &c, 0.1), 0.0, "content");
    let s = Stats(with(with(content(), StatKind::Social, 0.0), StatKind::Satiety, 50.0));
    let want = 0.1 * urgency(&c, StatKind::Social, 0.0);
    assert!((wander_score(&s, &c, 0.1) - want).abs() < 1e-6);
    assert_eq!(wander_score(&s, &c, 0.0), 0.0, "share 0 turns it off");
}

/// N12: a needy creature that sees nothing for its need wanders, with Wander's score as the decision's score. Pure.
#[test]
fn n12_needy_with_nothing_in_sight_wanders_with_its_score() {
    let c = curves();
    let s = Stats(with(content(), StatKind::Social, 0.0));
    let soc = adv(Some((blue(), LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, 40.0)], 10.0, 12, None);
    let list = ads(vec![soc]);
    let t = targets(&[(blue(), LayerGroup::Lower)]);
    let v = seen(&[hit(0, f32::INFINITY)]);
    let d = decide(&list, &t, sn(&v), &s, &c, SOCIALIZE, Vec2::ZERO, &cfg());
    assert_eq!(d.action, ActionId::WANDER, "decision: {d:?}");
    assert!((d.score - wander_score(&s, &c, cfg().wander_share)).abs() < 1e-6);
}

// ---- N4 Out of reach ------------------------------------------------------------------------------

#[test]
fn n4_distance_weight_is_zero_at_atten_and_beyond() {
    let a = eat(12);
    let c = curves();
    let s = Stats(with(content(), StatKind::Satiety, 15.0));
    let at = |d: f32| hit(6, d);
    assert_eq!(score(&a, Some(&at(10.0)), &s, &c), 0.0, "dist = atten");
    assert_eq!(score(&a, Some(&at(11.0)), &s, &c), 0.0, "dist = atten + 1");
    let half = score(&a, Some(&at(5.0)), &s, &c);
    let expect = 0.5 * stat_weight(&a, &s, &c) * 0.5;
    assert!((half - expect).abs() < 1e-6, "at atten/2: {half}, expected {expect}");
    assert!(half > 0.0);
}

// ---- N5 Near and urgent ---------------------------------------------------------------------------

#[test]
fn n5_near_and_urgent_beats_plenty_and_far() {
    let c = curves();
    let s = Stats(with(with(content(), StatKind::Satiety, 10.0), StatKind::Social, 60.0));
    let eat_a = eat(12);
    let soc = adv(Some((blue(), LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, 40.0)], 10.0, 12, None);
    let list = ads(vec![eat_a, soc]);
    let t = targets(&[(green(), LayerGroup::Lower), (blue(), LayerGroup::Lower)]);
    let v = seen(&[hit(3, 1.0), hit(200, 9.0)]);
    let d = decide(&list, &t, sn(&v), &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(d.action, EAT, "decision: {d:?}");
}

// ---- N6 Safety interrupt --------------------------------------------------------------------------

#[test]
fn n6_safety_interrupt() {
    n6_drop_of_30_rescores_next_tick();
    n6_drop_of_5_waits_for_the_slice();
}

/// A creature with a Flee advertiser on the pike colour and a hand-written VisionResult.
fn flee_creature(app: &mut App) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 { pos: texel_pos(50, 50), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Stats(content()),
            curves(),
            ads(vec![adv(Some((red(), LayerGroup::Higher)), FLEE, &[(StatKind::Safety, 60.0)], 10.0, 6, None)]),
            VisionResult::default(),
        ))
        .id()
}

fn set_vision(app: &mut App, e: Entity, h: VisionHit) {
    app.world_mut().get_mut::<VisionResult>(e).unwrap().hits = [h].into_iter().collect();
}

fn set_safety(app: &mut App, e: Entity, v: f32) {
    app.world_mut().get_mut::<Stats>(e).unwrap().0[StatKind::Safety.index()] = v;
}

fn interrupts(app: &App) -> u32 {
    app.world().resource::<NeedsMetrics>().interrupts
}

/// Runs until the creature's last_tick changes from `from`, and returns the new tick.
fn next_score(app: &mut App, e: Entity, from: u64) -> u64 {
    for _ in 0..3 {
        app.update();
        let t = state(app, e).last_tick;
        if t != from {
            return t;
        }
    }
    panic!("no re-score after tick {from}");
}

fn n6_drop_of_30_rescores_next_tick() {
    // Re-score every 3 ticks: the slice's score at t, the drop at t+1 re-scores at once, not at t+3.
    let mut app = bare_app(3);
    let e = flee_creature(&mut app);
    // Tick 1 attaches; tick 2 is this creature's slice (Wander, no hit yet): t = 2, and the next slice is t + 3.
    run_ticks(&mut app, 2);
    let t = state(&app, e).last_tick;
    assert_eq!(t, 2, "scored on the slice");
    assert_eq!(decision(&app, e).action, ActionId::WANDER);
    set_safety(&mut app, e, 70.0);
    set_vision(&mut app, e, hit(9, 2.0));
    app.update(); // tick t+1
    assert_eq!(now(&app), t + 1);
    assert_eq!(state(&app, e).last_tick, t + 1, "re-scored at once, not at t+3");
    assert_eq!(decision(&app, e).action, FLEE);
    assert_eq!(interrupts(&app), 1);
}

fn n6_drop_of_5_waits_for_the_slice() {
    let mut app = bare_app(3);
    let e = flee_creature(&mut app);
    run_ticks(&mut app, 2);
    let t = state(&app, e).last_tick;
    assert_eq!(t, 2, "scored on the slice");
    set_safety(&mut app, e, 95.0);


    set_vision(&mut app, e, hit(9, 2.0));
    app.update(); // t+1
    assert_eq!(state(&app, e).last_tick, t, "a drop of 5 does not re-score");
    assert_eq!(interrupts(&app), 0);
    assert_ne!(decision(&app, e).action, FLEE);
    let t3 = next_score(&mut app, e, t);
    assert_eq!(t3, t + 3, "re-scores on its slice");
    // Safety 95 leaves Flee's score at about 0.002, under the idle threshold: Wander.
    assert_eq!(decision(&app, e).action, ActionId::WANDER);
}

// ---- N7 Ties --------------------------------------------------------------------------------------

#[test]
fn n7_ties_go_to_the_lower_index_and_jitter_changes_at_most_once() {
    let c = curves();
    let s = Stats(with(content(), StatKind::Social, 60.0));
    let t = targets(&[(green(), LayerGroup::Lower), (blue(), LayerGroup::Lower)]);
    let make = |full_a: u16, full_b: u16| {
        ads(vec![
            adv(Some((green(), LayerGroup::Lower)), EAT, &[(StatKind::Social, 40.0)], 10.0, full_a, None),
            adv(Some((blue(), LayerGroup::Lower)), SOCIALIZE, &[(StatKind::Social, 40.0)], 10.0, full_b, None),
        ])
    };
    // Identical scores: count 500 against full 1000 each.
    let v = seen(&[hit(500, 2.0), hit(500, 2.0)]);
    let same = make(1000, 1000);
    for _ in 0..100 {
        let d = decide(&same, &t, sn(&v), &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
        assert_eq!(d.action, EAT, "a tie picks the lower index");
    }

    // Jitter each score by up to 5% at random on every re-score. colorW = 0.5 × f, f in 0.95..=1.05.
    let mut rng = SimRng::from_seed(SEED);
    let mut current = ActionId::WANDER;
    let mut changes = 0u32;
    for _ in 0..100 {
        let fa = rng.range_f32(0.95, 1.05);
        let fb = rng.range_f32(0.95, 1.05);
        let full_a = (500.0 / (0.5 * fa)).round() as u16;
        let full_b = (500.0 / (0.5 * fb)).round() as u16;
        let d = decide(&make(full_a, full_b), &t, sn(&v), &s, &c, current, Vec2::ZERO, &cfg());
        if d.action != current {
            changes += 1;
        }
        current = d.action;
    }
    assert!(changes <= 1, "decision changed {changes} times");
}

// ---- N8 Falling asleep ----------------------------------------------------------------------------

#[test]
fn n8_falling_asleep() {
    n8_energy_3_forces_sleep();
    n8_energy_40_food_wins();
}

fn sleep_and_eat() -> Advertisers {
    ads(vec![
        // Hungry and lonely: food that also comforts, so its score is high.
        adv(Some((green(), LayerGroup::Lower)), EAT, &[(StatKind::Satiety, 40.0), (StatKind::Social, 40.0)], 10.0, 12, None),
        adv(None, SLEEP, &[(StatKind::Energy, 60.0)], 0.0, 0, Some(0.9)),
    ])
}

fn n8_energy_3_forces_sleep() {
    let c = curves();
    let t = targets(&[(green(), LayerGroup::Lower)]);
    let v = seen(&[hit(12, 0.5)]);
    let ads = sleep_and_eat();
    // Energy 3, Satiety 0, Social 0.
    let s = Stats([0.0, 3.0, 100.0, 100.0, 100.0, 0.0, 0.0]);
    assert!(urgency(&c, StatKind::Energy, 3.0) >= 0.9);
    let eat_w = score(&ads.0[0], Some(&v.hits[0]), &s, &c);
    let sleep_w = score(&ads.0[1], None, &s, &c);
    assert!(eat_w > sleep_w, "precondition: eat {eat_w} should outscore sleep {sleep_w}");
    let d = decide(&ads, &t, sn(&v), &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(d.action, SLEEP, "decision: {d:?}");
}

fn n8_energy_40_food_wins() {
    let c = curves();
    let t = targets(&[(green(), LayerGroup::Lower)]);
    let v = seen(&[hit(12, 0.5)]);
    let ads = sleep_and_eat();
    let s = Stats([0.0, 40.0, 100.0, 100.0, 100.0, 0.0, 0.0]);
    assert!(urgency(&c, StatKind::Energy, 40.0) < 0.9);
    let d = decide(&ads, &t, sn(&v), &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(d.action, EAT, "decision: {d:?}");
}
