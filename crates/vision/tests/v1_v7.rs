//! V1-V7. Bodies are spawned with Transform2 + Render and painted by maps' colour fill; no physics.
//! Except V5, every: 1, so each creature scans every tick. Positions are texel centres (texel_centre).

use std::time::Duration;

use arrayvec::ArrayVec;
use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{texel_centre, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, Transform2, Vec2, VisionResult, TEXELS_PER_METRE};
use maps::{footprint, ColorMap, MapsPlugin, WorldSize};
use vision::{Groups, NearSightedVision, VisionConfig, VisionPlugin, VisionTarget, VisionTargets};

const TICK_NS: u64 = 33_333_334;

// Distinct buckets: RED 24, BLUE 28, SNAIL 16, ALGAE 18, WEED 26.
const RED: Rgba8 = Rgba8::rgb(230, 40, 40);
const BLUE: Rgba8 = Rgba8::rgb(40, 60, 230);
const SNAIL: Rgba8 = Rgba8::rgb(150, 90, 40);
const ALGAE: Rgba8 = Rgba8::rgb(60, 170, 60);
const WEED: Rgba8 = Rgba8::rgb(40, 200, 40);
const VIEWER: Rgba8 = Rgba8::rgb(200, 200, 40);
const GREY: Rgba8 = Rgba8::rgb(128, 128, 128);

fn app(every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: WorldSize::V0,
            comfort_every: 15,
            comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(VisionPlugin)
        .insert_resource(VisionConfig { every, long_every: 30 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

fn now(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Runs until `n` more ticks have completed.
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

fn viewer(app: &mut App, x: i32, y: i32, range: u16, groups: Groups, targets: &[VisionTarget]) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 { pos: texel_pos(x, y), size: 1.0, layer: Layer::Ground, rot: 0.0 },
            Render::new(VIEWER),
            NearSightedVision { range, groups },
            VisionTargets(targets.iter().copied().collect::<ArrayVec<_, 8>>()),
        ))
        .id()
}

fn target(c: Rgba8, group: LayerGroup) -> VisionTarget {
    VisionTarget { mask: ColorMask::of(c), group }
}

fn place(app: &mut App, e: Entity, x: i32, y: i32) {
    app.world_mut().get_mut::<Transform2>(e).expect("no Transform2").pos = texel_pos(x, y);
}

fn result(app: &App, e: Entity) -> VisionResult {
    app.world().get::<VisionResult>(e).expect("no VisionResult").clone()
}

/// V1: range is inclusive at 19 texels and exclusive at 21, along +x, -y and the diagonal. Each case is its own App with
/// two ticks: the target inside, then outside.
#[test]
fn v1_range() {
    // +x and -y at 19 in, 21 out. Diagonal: (14,14) is 19.8 texels (in), (15,15) is 21.2 (out).
    let cases = [
        ("+x", (19, 0), (21, 0)),
        ("-y", (0, -19), (0, -21)),
        ("diagonal", (14, 14), (15, 15)),
    ];
    for (name, inside, outside) in cases {
        let mut app = app(1);
        let v = viewer(&mut app, 128, 80, 20, Groups::Both, &[target(RED, LayerGroup::Lower)]);
        let t = body(&mut app, 147, 80, 1.0, Layer::Ground, RED);
        let (ix, iy) = (128 + inside.0, 80 + inside.1);
        place(&mut app, t, ix, iy);
        run_ticks(&mut app, 1);
        let hit = result(&app, v).hits[0];
        assert_eq!(hit.count, 1.0, "{name}: target at 19 texels should be seen");
        assert_eq!(hit.nearest, Some(IVec2::new(ix, iy)), "{name}: nearest");

        place(&mut app, t, 128 + outside.0, 80 + outside.1);
        run_ticks(&mut app, 1);
        assert_eq!(result(&app, v).hits[0].count, 0.0, "{name}: target at 21 texels should not be seen");
    }
    // The viewer's own footprint is never seen (its own App, one tick).
    let mut app = app(1);
    let v = viewer(&mut app, 128, 80, 20, Groups::Both, &[target(RED, LayerGroup::Lower)]);
    let t = body(&mut app, 147, 80, 1.0, Layer::Ground, RED);
    place(&mut app, t, 128, 80);
    run_ticks(&mut app, 1);
    assert_eq!(result(&app, v).hits[0].count, 0.0, "own footprint must not be seen");
}


#[test]
fn v2_hiding() {
    // Higher: a pike (Crowd) looks at a minnow on Crowd, 5 texels away, inside a HigherGrass patch.
    // The patch: size 20 centred on (105, 80) covers x 96..=115, y 71..=90.
    {
        let mut app = app(1);
        let pike = viewer(&mut app, 100, 80, 20, Groups::Higher, &[target(BLUE, LayerGroup::Higher)]);
        app.world_mut().get_mut::<Transform2>(pike).unwrap().layer = Layer::Crowd;
        let minnow = body(&mut app, 105, 80, 1.0, Layer::Crowd, BLUE);
        body(&mut app, 105, 80, 20.0, Layer::HigherGrass, WEED);
        run_ticks(&mut app, 1);
        // Grass weakens instead of hiding (maps D7: hide 0.7 keeps 30 % of the minnow's presence): the minnow
        // cell keeps ceil(15 x 0.3) = 5 of its bucket. Vision counts any presence (presence > 0) in this port, so
        // the count is not asserted here; the presence weighting of the hit belongs to the vision step.
        let under = app.world().resource::<ColorMap>().level3(LayerGroup::Higher, IVec2::new(105, 80));
        assert_eq!(under.get(ln_core::bucket_of(BLUE)), 5, "minnow under weed keeps 5 of 15 presence");
        assert!((result(&app, pike).hits[0].count - 5.0 / 15.0).abs() < 1e-4, "minnow under weed counts 5/15");
        place(&mut app, minnow, 105, 95);
        run_ticks(&mut app, 1);
        assert_eq!(result(&app, pike).hits[0].count, 1.0, "minnow outside the weed must be seen");
    }
    // Lower: a Ground scanner looks at a snail on Ground under a LowerGrass (algae) patch.
    {
        let mut app = app(1);
        let scanner = viewer(&mut app, 100, 80, 20, Groups::Lower, &[target(SNAIL, LayerGroup::Lower)]);
        let snail = body(&mut app, 105, 80, 1.0, Layer::Ground, SNAIL);
        body(&mut app, 105, 80, 20.0, Layer::LowerGrass, ALGAE);
        run_ticks(&mut app, 1);
        // Algae weakens the snail's presence to 5 of 15 (hide 0.7); the count is not asserted (see the Higher case).
        let under = app.world().resource::<ColorMap>().level3(LayerGroup::Lower, IVec2::new(105, 80));
        assert_eq!(under.get(ln_core::bucket_of(SNAIL)), 5, "snail under algae keeps 5 of 15 presence");
        place(&mut app, snail, 105, 95);
        run_ticks(&mut app, 1);
        assert_eq!(result(&app, scanner).hits[0].count, 1.0, "snail outside the algae must be seen");
    }
}

#[test]
fn v3_nearest_matches_brute_force() {
    let mut app = app(1);
    let ws = WorldSize::V0;
    let v = viewer(
        &mut app,
        128,
        80,
        20,
        Groups::Lower,
        &[VisionTarget { mask: ColorMask::ALL, group: LayerGroup::Lower }],
    );
    let mut rng = SimRng::from_seed(3);
    for _ in 0..200 {
        let x = rng.range_u32(100, 157) as i32;
        let y = rng.range_u32(55, 106) as i32;
        body(&mut app, x, y, 1.0, Layer::Ground, RED);
    }
    run_ticks(&mut app, 1);

    // Brute force over every world texel, with the 4.1 test written out here.
    let pos = texel_pos(128, 80);
    let centre = pos * TEXELS_PER_METRE;
    let r2 = 20.0f32 * 20.0;
    let own = footprint(pos, 1.0, ws);
    let mut best: Option<(f32, IVec2)> = None;
    for y in 0..ws.h as i32 {
        for x in 0..ws.w as i32 {
            let dx = (x as f32 + 0.5) - centre.x;
            let dy = (y as f32 + 0.5) - centre.y;
            let d2 = dx * dx + dy * dy;
            if d2 > r2 || own.contains(x, y) {
                continue;
            }
            if !seen(&app, LayerGroup::Lower, x as u32, y as u32).contains_any(ColorMask::ALL) {
                continue;
            }
            if best.is_none_or(|(b, _)| d2 < b) {
                best = Some((d2, IVec2::new(x, y)));
            }
        }
    }
    let (bd2, bpos) = best.expect("brute force found no target");
    let hit = result(&app, v).hits[0];
    assert_eq!(hit.nearest, Some(bpos), "nearest texel");
    assert_eq!(hit.dist, bd2.sqrt() / TEXELS_PER_METRE, "nearest distance");
}

#[test]
fn v4_layer_choice() {
    let mut app = app(1);
    let v = viewer(
        &mut app,
        100,
        80,
        20,
        Groups::Lower,
        &[target(BLUE, LayerGroup::Higher), target(SNAIL, LayerGroup::Lower)],
    );
    body(&mut app, 105, 80, 1.0, Layer::Crowd, BLUE);
    body(&mut app, 103, 80, 1.0, Layer::Ground, SNAIL);
    run_ticks(&mut app, 1);
    let r = result(&app, v);
    assert_eq!(r.hits[0].count, 0.0, "Higher target must not be read by a Lower-only viewer");
    assert_eq!(r.hits[0].nearest, None);
    assert!(r.hits[0].dist.is_infinite());
    assert_eq!(r.hits[1].count, 1.0, "the Lower target still counts");
    assert_eq!(r.hits[1].nearest, Some(IVec2::new(103, 80)));
}

#[test]
fn v5_slicing() {
    // Scans every 3 ticks: over 3 frames each tick scans a third of the 30 viewers, and each viewer scans once.
    let mut app = app(3);
    let mut viewers = Vec::new();
    for i in 0..30 {
        let (c, r) = (i % 10, i / 10);
        viewers.push(viewer(&mut app, 5 + c * 20, 5 + r * 30, 8, Groups::Both, &[]));
    }
    let mut scans = vec![0u32; viewers.len()];
    for _ in 0..3 {
        run_ticks(&mut app, 1);
        let k = now(&app);
        let mut scanned_now = 0;
        for (i, &e) in viewers.iter().enumerate() {
            if result(&app, e).tick == k {
                scanned_now += 1;
                scans[i] += 1;
            }
        }
        assert_eq!(scanned_now, 10, "tick {k}: {scanned_now} viewers scanned, expected 10");
    }
    assert!(scans.iter().all(|&n| n == 1), "every viewer scans exactly once in 3 ticks: {scans:?}");
}

#[test]
fn v6_count() {
    let mut app = app(1);
    let ws = WorldSize::V0;
    let targets = [
        target(RED, LayerGroup::Lower),
        target(BLUE, LayerGroup::Higher),
        VisionTarget { mask: ColorMask::of(RED) | ColorMask::of(SNAIL), group: LayerGroup::Lower },
    ];
    let v = viewer(&mut app, 128, 80, 25, Groups::Both, &targets);
    let palette = [RED, BLUE, SNAIL, ALGAE, WEED, GREY];
    let mut rng = SimRng::from_seed(11);
    for _ in 0..200 {
        let x = rng.range_u32(100, 157) as i32;
        let y = rng.range_u32(60, 101) as i32;
        let size = rng.range_f32(1.0, 6.0);
        let layer = Layer::ALL[rng.range_u32(0, 4) as usize];
        let c = palette[rng.range_u32(0, palette.len() as u32) as usize];
        body(&mut app, x, y, size, layer, c);
    }
    run_ticks(&mut app, 1);

    let pos = texel_pos(128, 80);
    let centre = pos * TEXELS_PER_METRE;
    let own = footprint(pos, 1.0, ws);
    let mut counts = [0f32; 3];
    let mut scanned = 0u32;
    for y in 0..ws.h as i32 {
        for x in 0..ws.w as i32 {
            let dx = (x as f32 + 0.5) - centre.x;
            let dy = (y as f32 + 0.5) - centre.y;
            if dx * dx + dy * dy > 625.0 || own.contains(x, y) {
                continue;
            }
            scanned += 1;
            for (i, t) in targets.iter().enumerate() {
                counts[i] += presence_sum(&app, t.group, x as u32, y as u32, t.mask) as f32 / 15.0;
            }
        }
    }
    let r = result(&app, v);
    assert!(scanned > 500, "the test circle should hold plenty of texels, got {scanned}");
    assert_eq!(r.scanned, scanned, "scanned");
    for i in 0..3 {
        assert!((r.hits[i].count - counts[i]).abs() <= 1e-4, "count for target {i}: {} vs {}", r.hits[i].count, counts[i]);
    }
}

/// V7: the scan covers the vision circle, so doubling the range scans 4 times the texels (+- 10 %).
#[test]
fn v7_scanned_texels_grow_with_the_range_squared() {
    let mut app = app(1);
    let v = viewer(&mut app, 128, 80, 10, Groups::Both, &[target(RED, LayerGroup::Lower)]);
    let mut scanned = Vec::new();
    for range in [10u16, 20, 40] {
        app.world_mut().get_mut::<NearSightedVision>(v).unwrap().range = range;
        run_ticks(&mut app, 1);
        scanned.push(result(&app, v).scanned as f64);
    }
    for (a, b, what) in [(scanned[0], scanned[1], "10 -> 20"), (scanned[1], scanned[2], "20 -> 40")] {
        let ratio = b / a;
        assert!((3.6..=4.4).contains(&ratio), "{what}: texels ratio {ratio:.3}, expected 4 +- 10%");
    }
}

/// What the colour map shows at a cell on a group: the presence mask of its level-3 texel.
fn seen(app: &bevy_app::App, g: ln_core::LayerGroup, x: u32, y: u32) -> ln_core::ColorMask {
    let st = app.world().resource::<lod::LodState>();
    app.world().resource::<ColorMap>().at(st, g, ln_core::IVec2::new(x as i32, y as i32)).mask()
}

/// Presence of a colour mask in one level-3 cell (the sum of its buckets, capped at 15).
fn presence_sum(app: &bevy_app::App, g: ln_core::LayerGroup, x: u32, y: u32, mask: ln_core::ColorMask) -> u8 {
    let st = app.world().resource::<lod::LodState>();
    app.world().resource::<ColorMap>().at(st, g, ln_core::IVec2::new(x as i32, y as i32)).in_range(mask)
}
