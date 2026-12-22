//! N9–N11: the near hit wins over the long one (N-D1), the long hit is scored by the same formula, and vision's long
//! result reaches needs. N9 and N10 are pure calls; N11 is an app with one creature, all cadences 1.

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{ColorMask,
    texel_centre, ActionId, ColorRange, Curve, CorePlugin, Decision, HueSpan, IVec2, Layer, LayerGroup, LongVisionResult, Lod, Render,
    Rgba8, SimTick, Transform2, Vec2, VisionHit, VisionResult,
};
use maps::{MapsPlugin, WorldSize};
use needs::{choose, stat_weight, Advertiser, Advertisers, LookFor, NeedCurves, NeedsConfig, NeedsMetrics, NeedsPlugin, Seen};
use stats::{StatKind, Stats};
use vision::{Groups, LongRangeVision, NearSightedVision, VisionConfig, VisionPlugin, VisionTargets};

const TICK_NS: u64 = 33_333_334;
const SEED: u64 = 3;

const EAT: ActionId = ActionId(1);
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const MINNOW: Rgba8 = Rgba8::rgb(200, 200, 40);

fn green() -> ColorRange {
    ColorRange { hue: Some(HueSpan { min: 400, max: 620 }), val_min: 40, val_max: 255, include_grey: false }
}

fn curves() -> NeedCurves {
    let rising = Curve::new(&[(0.0, 0.0), (25.0, 0.0625), (50.0, 0.25), (75.0, 0.5625), (100.0, 1.0)]).expect("curve");
    NeedCurves([Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), Curve::square(), rising])
}

/// Satiety 15, everything else content: Eat is the only need.
fn hungry() -> Stats {
    Stats([15.0, 100.0, 100.0, 100.0, 100.0, 100.0, 0.0])
}

fn eat_with(atten: f32) -> Advertiser {
    let mut deltas = ArrayVec::new();
    deltas.push((StatKind::Satiety, 40.0));
    deltas.push((StatKind::Toilet, 5.0));
    Advertiser { look_for: Some(LookFor { color: green(), group: LayerGroup::Lower }), action: EAT, deltas, atten, full_count: 12, force_at: None }
}

fn ads(list: Vec<Advertiser>) -> Advertisers {
    Advertisers(list.into_iter().collect())
}

fn targets() -> VisionTargets {
    let mut t = ArrayVec::new();
    t.push(vision::VisionTarget { mask: green().to_mask(), group: LayerGroup::Lower });
    VisionTargets(t)
}

fn hit(count: f32, nearest: Option<IVec2>, dist: f32, lod: Lod) -> VisionHit {
    VisionHit { count, nearest, dist, lod }
}

fn near_of(h: VisionHit) -> VisionResult {
    VisionResult { hits: [h].into_iter().collect(), scanned: 0, tick: 0 }
}

fn long_of(h: VisionHit) -> LongVisionResult {
    LongVisionResult { hits: [h].into_iter().collect(), scanned: 0, tick: 0 }
}

fn cfg() -> NeedsConfig {
    NeedsConfig::default()
}

/// N9: a near hit at 3 m wins over a long hit for the same target at 2 m. The decision aims at the near cell.
#[test]
fn n9_near_hit_wins_over_a_long_hit() {
    let near_cell = IVec2::new(30, 40);
    let long_cell = IVec2::new(20, 40);
    let near = near_of(hit(12.0, Some(near_cell), 3.0, Lod::L3));
    let long = long_of(hit(12.0, Some(long_cell), 2.0, Lod::L0));
    let seen = Seen { near: &near, long: Some(&long) };
    let s = hungry();
    let c = curves();
    let ch = choose(&ads(vec![eat_with(10.0)]), &targets(), seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(ch.decision.action, EAT, "decision: {:?}", ch.decision);
    assert_eq!(ch.decision.target, texel_centre(near_cell));
    assert!(!ch.long);
}

/// N10: with no near match, the long hit is scored by the same formula. Count 6 of full 12 gives 0.5; at 12 m with atten 24
/// the distance weight is 0.5. The score is 0.5 × stat weight × 0.5 and the target is the long cell. With atten 10: Wander.
#[test]
fn n10_long_hit_is_scored_by_the_same_formula() {
    let long_cell = IVec2::new(120, 40);
    let near = VisionResult::default();
    let long = long_of(hit(6.0, Some(long_cell), 12.0, Lod::L0));
    let seen = Seen { near: &near, long: Some(&long) };
    let s = hungry();
    let c = curves();

    let a = eat_with(24.0);
    let expected = 0.5 * stat_weight(&a, &s, &c) * 0.5;
    let ch = choose(&ads(vec![a]), &targets(), seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(ch.decision.action, EAT, "decision: {:?}", ch.decision);
    assert!((ch.decision.score - expected).abs() < 1e-4, "score {} expected {expected}", ch.decision.score);
    assert_eq!(ch.decision.target, texel_centre(long_cell));
    assert!(ch.long);

    let ch = choose(&ads(vec![eat_with(10.0)]), &targets(), seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg());
    assert_eq!(ch.decision.action, ActionId::WANDER, "decision: {:?}", ch.decision);
}

fn texel_pos(x: i32, y: i32) -> Vec2 {
    texel_centre(IVec2::new(x, y))
}

/// N11: vision's long result reaches needs. One hungry creature (near range 15 cells, long range 100 cells) and algae
/// 5 m away: outside the near circle, inside the long one. Within 3 ticks it decides Eat on the algae, from the long
/// result, and metrics.long is 1.
#[test]
fn n11_vision_long_result_reaches_needs() {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: SEED })
        .add_plugins(MapsPlugin { size: WorldSize::V0, comfort_every: 15, comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(VisionPlugin)
        .add_plugins(NeedsPlugin)
        .insert_resource(VisionConfig { every: 1, long_every: 1 })
        .insert_resource(NeedsConfig { every: 1, ..NeedsConfig::default() })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));

    let algae = app
        .world_mut()
        .spawn((Transform2 { pos: texel_pos(150, 80), size: 3.0, layer: Layer::Ground, rot: 0.0 }, Render::new(ALGAE)))
        .id();
    let creature: Entity = app
        .world_mut()
        .spawn((
            Transform2 { pos: texel_pos(100, 80), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(MINNOW),
            NearSightedVision { range: 15, groups: Groups::Both },
            LongRangeVision { range: 100, groups: Groups::Both, refine_k: 8 },
            hungry(),
            curves(),
            ads(vec![eat_with(10.0)]),
        ))
        .id();

    let target = app.world().resource::<SimTick>().0 + 3;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }

    let d: Decision = *app.world().get::<Decision>(creature).expect("no Decision");
    assert_eq!(d.action, EAT, "decision: {d:?}");
    let at = app.world().get::<Transform2>(algae).unwrap().pos;
    assert!(d.target.distance(at) < 0.3, "target {:?} not on the algae at {:?}", d.target, at);
    assert_eq!(app.world().resource::<NeedsMetrics>().long, 1);
}

// ---- N12–N13: the failed-attempt memory (FailedTargets). Pure calls. ----

use needs::FailedTargets;

fn mask_a() -> ColorMask {
    ColorMask(0b01)
}

/// N12: FailedTargets keeps at most 8 entries (a full list replaces the one that expires first), an entry counts
/// only while now < until_tick, and a match needs the same action, the same colour mask and a position within the radius.
#[test]
fn n12_failed_targets_cap_expiry_and_match() {
    let mut f = FailedTargets::default();
    for i in 0..8u64 {
        f.record(EAT, mask_a(), Vec2::new(i as f32 * 10.0, 0.0), 0, 100 + i);
    }
    assert_eq!(f.0.len(), 8);
    // Ninth: the earliest-expiring (until 100, at x = 0) goes.
    f.record(EAT, mask_a(), Vec2::new(500.0, 0.0), 0, 200);
    assert_eq!(f.0.len(), 8);
    assert!(!f.matches(EAT, mask_a(), Vec2::new(0.0, 0.0), 0, 1.0), "oldest entry replaced");
    assert!(f.matches(EAT, mask_a(), Vec2::new(500.0, 0.0), 0, 1.0));

    // Expiry at until_tick: live at 107, gone at 108 (x = 70 had until 107).
    assert!(f.matches(EAT, mask_a(), Vec2::new(70.0, 0.0), 106, 1.0));
    assert!(!f.matches(EAT, mask_a(), Vec2::new(70.0, 0.0), 107, 1.0));

    // Radius, mask and action must all agree.
    assert!(f.matches(EAT, mask_a(), Vec2::new(500.6, 0.0), 0, 1.0));
    assert!(!f.matches(EAT, mask_a(), Vec2::new(502.0, 0.0), 0, 1.0), "beyond the radius");
    assert!(!f.matches(EAT, ColorMask(0b10), Vec2::new(500.0, 0.0), 0, 1.0), "other mask");
    assert!(!f.matches(ActionId(9), mask_a(), Vec2::new(500.0, 0.0), 0, 1.0), "other action");

    // Writing drops expired entries first, so a stale list never forces a live replacement.
    f.record(EAT, mask_a(), Vec2::new(900.0, 0.0), 150, 300);
    assert_eq!(f.0.len(), 2, "only the until-200 and the new entry are live");
}

/// N13: choose_with skips an advertiser whose target matches a live failed entry (so the other one wins), and takes
/// it again once the entry has expired. Two Eat advertisers on different colours; the nearer one is remembered.
#[test]
fn n13_choose_skips_a_remembered_failed_target() {
    let blue = ColorRange { hue: Some(HueSpan { min: 900, max: 1100 }), val_min: 40, val_max: 255, include_grey: false };
    let mut deltas = ArrayVec::new();
    deltas.push((StatKind::Satiety, 40.0));
    let other = Advertiser { look_for: Some(LookFor { color: blue, group: LayerGroup::Lower }), action: EAT, deltas, atten: 10.0, full_count: 12, force_at: None };
    let list = ads(vec![eat_with(10.0), other]);
    let mut t = ArrayVec::new();
    t.push(vision::VisionTarget { mask: green().to_mask(), group: LayerGroup::Lower });
    t.push(vision::VisionTarget { mask: blue.to_mask(), group: LayerGroup::Lower });
    let t = VisionTargets(t);
    let green_cell = IVec2::new(30, 40);
    let blue_cell = IVec2::new(60, 40);
    let near = VisionResult {
        hits: [hit(12.0, Some(green_cell), 1.0, Lod::L3), hit(12.0, Some(blue_cell), 4.0, Lod::L3)].into_iter().collect(),
        scanned: 0,
        tick: 0,
    };
    let seen = Seen { near: &near, long: None };
    let (s, c) = (hungry(), curves());
    let cfg = NeedsConfig::default();

    let none = FailedTargets::default();
    let d = needs::choose_with(&list, &t, seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg, 10, &none).decision;
    assert_eq!(d.target_mask, green().to_mask(), "nothing remembered: the nearer green wins");

    let mut f = FailedTargets::default();
    f.record(EAT, green().to_mask(), texel_centre(green_cell), 10, 50);
    let d = needs::choose_with(&list, &t, seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg, 10, &f).decision;
    assert_eq!(d.action, EAT);
    assert_eq!(d.target_mask, blue.to_mask(), "the remembered green target is skipped");

    let d = needs::choose_with(&list, &t, seen, &s, &c, ActionId::WANDER, Vec2::ZERO, &cfg, 50, &f).decision;
    assert_eq!(d.target_mask, green().to_mask(), "expired: green is back");
}
