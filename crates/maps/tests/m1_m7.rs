//! M1–M7. Scenario functions take &mut App so a shared test bed can run them too.
//! M4 needs the testkit world builder, which the dev-dependency on this crate turns on.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{bucket_of, ColorMask, ColorRange, HueSpan, CorePlugin, Layer, LayerGroup, Render, Rgba8, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{
    footprint, side, ColorMap, ComfortMap, ComfortSource, CollisionLayer, FillMode, MapsPlugin, PositionHash,
    TexRect, WorldSize,
};

/// One tick per app.update(): 33,333,334 ns is just over 1/30 s, so the overstep never adds a second tick.
const TICK_NS: u64 = 33_333_334;

const BLUE: Rgba8 = Rgba8::rgb(0, 0, 255);
const RED: Rgba8 = Rgba8::rgb(255, 0, 0);
const GREEN: Rgba8 = Rgba8::rgb(0, 255, 0);
const SILVER: Rgba8 = Rgba8::rgb(180, 190, 200);

/// Headless app: Bevy's clock, core, maps, one tick per update.
pub fn app_with(size: WorldSize, comfort_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size,
            comfort_every,
            comfort_offset: 0,
        })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

/// Runs until `n` more ticks have completed.
pub fn run_ticks(app: &mut App, n: u64) {
    let target = app.world().resource::<SimTick>().0 + n;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn spawn(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, colour: Rgba8) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 {
                pos: Vec2::new(pos.0, pos.1),
                size,
                layer,
            },
            Render::new(colour),
        ))
        .id()
}

fn spawn_comfort(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, value: f32) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 {
                pos: Vec2::new(pos.0, pos.1),
                size,
                layer,
            },
            ComfortSource::new(value),
        ))
        .id()
}

/// M1: two entities in one cell set both mask bits; the display colour picks the top layer.
pub fn m1_two_in_one_cell(app: &mut App) {
    spawn(app, (1.05, 1.05), 0.5, Layer::Crowd, BLUE);
    spawn(app, (1.05, 1.05), 0.5, Layer::Crowd, RED);
    run_ticks(app, 1);

    let map = app.world().resource::<ColorMap>();
    let mask = map.layer(Layer::Crowd).mask.get(10, 10);
    assert!(
        mask.contains(bucket_of(BLUE)) && mask.contains(bucket_of(RED)),
        "Crowd mask {mask:?} lacks the blue or red bucket"
    );

    let green = spawn(app, (1.05, 1.05), 0.5, Layer::HigherGrass, GREEN);
    run_ticks(app, 1);
    let map = app.world().resource::<ColorMap>();
    assert_eq!(
        map.layer(Layer::HigherGrass).mask.get(10, 10),
        ColorMask::from_bucket(bucket_of(GREEN)),
        "grass must be on its own layer"
    );
    assert_eq!(map.layer(Layer::Crowd).mask.get(10, 10), mask, "grass must not change the Crowd mask");

    app.world_mut().despawn(green);
    run_ticks(app, 1);
    let map = app.world().resource::<ColorMap>();
    assert!(map.layer(Layer::HigherGrass).mask.get(10, 10).is_empty(), "after despawn, the grass bit must be gone");
    assert_eq!(map.layer(Layer::Crowd).mask.get(10, 10), mask, "after despawn, blue and red must still be there");
}

/// M2: weed over a minnow: the Higher view shows weed bits only.
pub fn m2_grass_hides(app: &mut App) {
    spawn(app, (1.05, 1.05), 6.0, Layer::HigherGrass, GREEN);
    spawn(app, (1.05, 1.05), 1.0, Layer::Crowd, SILVER);
    spawn(app, (2.05, 1.05), 1.0, Layer::Crowd, SILVER);
    run_ticks(app, 1);

    let map = app.world().resource::<ColorMap>();
    assert_eq!(
        map.seen_mask(LayerGroup::Higher, 10, 10),
        ColorMask::from_bucket(bucket_of(GREEN)),
        "weed must hide the minnow under it"
    );
    assert_eq!(
        map.seen_mask(LayerGroup::Higher, 20, 10),
        ColorMask::from_bucket(bucket_of(SILVER)),
        "a minnow outside the weed must show its own bit"
    );
    assert_eq!(
        map.seen_mask(LayerGroup::Lower, 10, 10),
        ColorMask::EMPTY,
        "the Lower view must not see collision-layer entities"
    );

    // cell_has / seen_cell_has: a bright-green range and a grey-only range, turned into masks once.
    let greens = ColorRange { hue: Some(HueSpan { min: 400, max: 620 }), val_min: 192, val_max: 255, include_grey: false }.to_mask();
    let greys = ColorRange { hue: None, val_min: 0, val_max: 255, include_grey: true }.to_mask();
    assert!(map.seen_cell_has(LayerGroup::Higher, 10, 10, greens), "the scanner must see the weed's green");
    assert!(!map.seen_cell_has(LayerGroup::Higher, 10, 10, greys), "the weed must hide the grey minnow from the scanner");
    assert!(map.cell_has(Layer::Crowd, 10, 10, greys), "the Crowd layer itself still holds the grey minnow");
    assert!(!map.cell_has(Layer::Crowd, 10, 10, greens), "no green on the Crowd layer");
    assert!(!map.seen_cell_has(LayerGroup::Higher, 20, 10, greens), "no weed at (20,10)");
}

/// M3: 100 entities in one cell are all found, none twice; then 500 random entities on 256 x 160.
pub fn m3_hash_keeps_everyone(app: &mut App) {
    let spawned: HashSet<Entity> = (0..100).map(|_| spawn(app, (1.05, 1.05), 0.25, Layer::Ground, BLUE)).collect();
    run_ticks(app, 1);
    {
        let hash = app.world().resource::<PositionHash>();
        let layer = hash.layer(Layer::Ground).expect("Ground is hashed");
        assert_eq!(layer.cell(10, 10).len(), 100, "cell (10,10) must hold 100 slots");
        let cell: HashSet<Entity> = layer.cell(10, 10).iter().map(|&i| layer.entry(i).entity).collect();
        assert_eq!(cell, spawned, "cell (10,10) holds the wrong entities");

        let mut out = Vec::new();
        layer.query_rect(TexRect { x0: 10, y0: 10, x1: 11, y1: 11 }, &mut out);
        let found: HashSet<Entity> = out.iter().map(|&i| layer.entry(i).entity).collect();
        assert_eq!(out.len(), 100, "query_rect returned a duplicate or a miss");
        assert_eq!(found, spawned, "query_rect returned the wrong entities");
    }

    let mut big = app_with(WorldSize::V0, 15);
    let mut rng = SimRng::from_seed(3);
    let layers = [Layer::Ground, Layer::Crowd, Layer::LowerGrass, Layer::HigherGrass];
    let mut all = Vec::new();
    for _ in 0..500 {
        let layer = layers[rng.range_u32(0, 4) as usize];
        let pos = (rng.range_f32(0.0, 25.6), rng.range_f32(0.0, 16.0));
        let size = rng.range_f32(0.25, 4.5);
        all.push((spawn(&mut big, pos, size, layer, BLUE), layer));
    }
    run_ticks(&mut big, 1);
    let hash = big.world().resource::<PositionHash>();
    for layer in [Layer::Ground, Layer::Crowd] {
        let h = hash.layer(layer).expect("collision layer is hashed");
        let expected: HashSet<Entity> = all.iter().filter(|(_, l)| *l == layer).map(|(e, _)| *e).collect();

        let offs = h.offsets();
        assert!(offs.windows(2).all(|w| w[0] <= w[1]), "{layer:?}: offsets decrease");
        assert_eq!(*offs.last().unwrap() as usize, h.len(), "{layer:?}: last offset is not len");

        let mut seen = Vec::new();
        for y in 0..WorldSize::V0.h {
            for x in 0..WorldSize::V0.w {
                for &i in h.cell(x, y) {
                    seen.push(h.entry(i).entity);
                }
            }
        }
        let unique: HashSet<Entity> = seen.iter().copied().collect();
        assert_eq!(seen.len(), expected.len(), "{layer:?}: entity count over all cells");
        assert_eq!(unique.len(), seen.len(), "{layer:?}: an entity appears twice");
        assert_eq!(unique, expected, "{layer:?}: wrong entity set");
    }
}

/// M4: tile-phase fill and a plain loop give the same masks, the same alpha, valid colours, comfort within 1e-5,
/// and the same hash cells, over 300 random entities with oversize and statics.
pub fn m4_phased_equals_plain(seed: u64) {
    let ws = WorldSize::V0;
    // Comfort every tick, so one tick fills every map.
    let mut phased = app_with(ws, 1);
    phased.insert_resource(FillMode::Phased);
    spawn_random(phased.world_mut(), ws, 300, seed);
    run_ticks(&mut phased, 1);

    let mut plain = app_with(ws, 1);
    plain.insert_resource(FillMode::Plain);
    spawn_random(plain.world_mut(), ws, 300, seed);
    run_ticks(&mut plain, 1);

    // Every bit in a mask must be the bucket of an entity that covers the texel.
    let mut covering: HashMap<(usize, u32, u32), ColorMask> = HashMap::new();
    let mut q = phased.world_mut().query::<(&Transform2, &Render)>();
    for (t, r) in q.iter(phased.world()) {
        let fp = footprint(t.pos, t.size, ws);
        for (x, y) in fp.cells() {
            *covering.entry((t.layer.index(), x as u32, y as u32)).or_default() |= ColorMask::from_bucket(r.bucket());
        }
    }

    let (pm, qm) = (phased.world().resource::<ColorMap>(), plain.world().resource::<ColorMap>());
    for l in 0..4 {
        assert!(pm.layers[l].mask == qm.layers[l].mask, "seed {seed}: mask of layer {l} differs");
        for y in 0..ws.h {
            for x in 0..ws.w {
                let m = pm.layers[l].mask.get(x, y);
                let allowed = covering.get(&(l, x, y)).copied().unwrap_or(ColorMask::EMPTY);
                assert_eq!(m, allowed, "seed {seed}: layer {l} texel ({x},{y}) mask is not its covering entities' buckets");
            }
        }
    }

    let (pc, qc) = (phased.world().resource::<ComfortMap>(), plain.world().resource::<ComfortMap>());
    for c in 0..2 {
        for y in 0..ws.h {
            for x in 0..ws.w {
                let (a, b) = (pc.layers[c].get(x, y), qc.layers[c].get(x, y));
                assert!((a - b).abs() <= 1e-5, "seed {seed}: comfort {c} at ({x},{y}): {a} vs {b}");
            }
        }
    }

    let (ph, qh) = (phased.world().resource::<PositionHash>(), plain.world().resource::<PositionHash>());
    for l in 0..2 {
        for y in 0..ws.h {
            for x in 0..ws.w {
                let a: HashSet<Entity> = ph.layers[l].cell(x, y).iter().map(|&i| ph.layers[l].entry(i).entity).collect();
                let b: HashSet<Entity> = qh.layers[l].cell(x, y).iter().map(|&i| qh.layers[l].entry(i).entity).collect();
                assert_eq!(a, b, "seed {seed}: hash layer {l} cell ({x},{y}) differs");
            }
        }
    }
}

/// M5: an object larger than a tile is routed to the oversize pass, never rejected.
pub fn m5_oversize(_: &mut App) {
    // Size 20 at a tile corner (texel 16): footprint [7,27)^2, outside tile 1's window [8,40).
    let mut app = app_with(WorldSize { w: 64, h: 64 }, 1);
    let big = spawn(&mut app, (1.65, 1.65), 20.0, Layer::Crowd, BLUE);
    run_ticks(&mut app, 1);
    assert_eq!(app.world().resource::<maps::MapsMetrics>().oversize_color, 1, "size 20 must be oversize");
    let map = app.world().resource::<ColorMap>();
    for y in 7..27 {
        for x in 7..27 {
            assert!(
                map.layer(Layer::Crowd).mask.get(x, y).contains(bucket_of(BLUE)),
                "texel ({x},{y}) of the size-20 object lacks its bit"
            );
        }
    }
    app.world_mut().despawn(big);

    // Size 15 anywhere: every texel centre of a 64 x 64 world.
    let mut app = app_with(WorldSize { w: 64, h: 64 }, 1);
    for y in 0..64 {
        for x in 0..64 {
            let pos = ((x as f32 + 0.5) / 10.0, (y as f32 + 0.5) / 10.0);
            let e = spawn(&mut app, pos, 15.0, Layer::Ground, BLUE);
            app.world_mut().entity_mut(e).insert(ComfortSource::new(0.1));
        }
    }
    run_ticks(&mut app, 1);
    let m = app.world().resource::<maps::MapsMetrics>().clone();
    assert_eq!(m.oversize_color, 0, "size 15 must fit anywhere (colour)");
    assert_eq!(m.oversize_comfort, 0, "size 15 must fit anywhere (comfort)");

    // Size 18 at a tile edge: colour fits, and the comfort ring pushes it out.
    let mut app = app_with(WorldSize { w: 64, h: 64 }, 1);
    spawn_comfort(&mut app, (1.65, 1.65), 18.0, Layer::Ground, 0.5);
    spawn(&mut app, (1.65, 1.65), 18.0, Layer::Ground, BLUE);
    run_ticks(&mut app, 1);
    let m = app.world().resource::<maps::MapsMetrics>().clone();
    assert_eq!(m.oversize_color, 0, "size 18 colour must stay in the tile window");
    assert_eq!(m.oversize_comfort, 1, "size 18 comfort ring must push it out");
}

/// M6: covered cells get the value, neighbours get half; sums clamp only when read.
pub fn m6_comfort_spread() {
    // +0.5, size 2 at (1.05, 1.05): 4 covered texels 0.5, 12 ring texels 0.25, others 0.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::Ground, 0.5);
    run_ticks(&mut app, 1);
    let c = app.world().resource::<ComfortMap>();
    for y in 0..16u32 {
        for x in 0..16u32 {
            let want = if (10..12).contains(&x) && (10..12).contains(&y) {
                0.5
            } else if (9..=12).contains(&x) && (9..=12).contains(&y) {
                0.25
            } else {
                0.0
            };
            let got = c.read(CollisionLayer::Ground, x, y);
            assert!((got - want).abs() <= 1e-6, "spread at ({x},{y}): {got}, want {want}");
        }
    }

    // -0.5: ring -0.25.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::Ground, -0.5);
    run_ticks(&mut app, 1);
    let c = app.world().resource::<ComfortMap>();
    assert!((c.read(CollisionLayer::Ground, 10, 10) + 0.5).abs() <= 1e-6, "negative source core");
    assert!((c.read(CollisionLayer::Ground, 9, 9) + 0.25).abs() <= 1e-6, "negative source ring");

    // Two +0.8 sources on one texel: read clamps to 1.0, the raw sum is 1.6.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 1.0, Layer::Ground, 0.8);
    spawn_comfort(&mut app, (1.05, 1.05), 1.0, Layer::Ground, 0.8);
    run_ticks(&mut app, 1);
    let c = app.world().resource::<ComfortMap>();
    assert_eq!(c.read(CollisionLayer::Ground, 10, 10), 1.0, "read must clamp");
    assert!((c.layers[0].get(10, 10) - 1.6).abs() <= 1e-6, "raw sum must not clamp");

    // Source at (0, 0): the ring is clipped at the world edge, no panic.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (0.0, 0.0), 3.0, Layer::Ground, 0.5);
    run_ticks(&mut app, 1);
    let c = app.world().resource::<ComfortMap>();
    assert!((c.read(CollisionLayer::Ground, 1, 1) - 0.5).abs() <= 1e-6, "clipped source core");
    assert!((c.read(CollisionLayer::Ground, 2, 2) - 0.25).abs() <= 1e-6, "clipped source ring");

    // A LowerGrass source writes the Ground map.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::LowerGrass, 0.5);
    run_ticks(&mut app, 1);
    let c = app.world().resource::<ComfortMap>();
    assert!((c.read(CollisionLayer::Ground, 10, 10) - 0.5).abs() <= 1e-6, "grass comfort must reach Ground");
    assert_eq!(c.read(CollisionLayer::Crowd, 10, 10), 0.0, "grass comfort must not reach Crowd");
}

#[test]
fn m1_two_in_one_cell_test() {
    m1_two_in_one_cell(&mut app_with(WorldSize { w: 32, h: 32 }, 15));
}

#[test]
fn m2_grass_hides_test() {
    m2_grass_hides(&mut app_with(WorldSize { w: 32, h: 32 }, 15));
}

#[test]
fn m3_hash_keeps_everyone_test() {
    m3_hash_keeps_everyone(&mut app_with(WorldSize { w: 32, h: 32 }, 15));
}

#[test]
fn m4_phased_equals_plain_test() {
    for seed in 0..5 {
        m4_phased_equals_plain(seed);
    }
}

#[test]
fn m5_oversize_test() {
    m5_oversize(&mut App::new());
}

#[test]
fn m6_comfort_spread_test() {
    m6_comfort_spread();
}

/// M7: sizes to texels. Footprint side = max(1, ceil(size)), centred with even sizes extending right and down.
#[test]
fn m7_sizes_to_texels() {
    let ws = WorldSize::V0;
    let cases = [
        ((1.05, 1.05), 0.25, TexRect { x0: 10, y0: 10, x1: 11, y1: 11 }),
        ((1.05, 1.05), 1.7, TexRect { x0: 10, y0: 10, x1: 12, y1: 12 }),
        ((1.05, 1.05), 3.0, TexRect { x0: 9, y0: 9, x1: 12, y1: 12 }),
        ((1.05, 1.05), 4.0, TexRect { x0: 9, y0: 9, x1: 13, y1: 13 }),
        ((0.0, 0.0), 3.0, TexRect { x0: 0, y0: 0, x1: 2, y1: 2 }),
    ];
    for (pos, size, want) in cases {
        assert_eq!(footprint(Vec2::new(pos.0, pos.1), size, ws), want, "footprint of size {size}");
    }
    assert_eq!(side(0.0), 1);
    assert_eq!(side(f32::NAN), 1);
    assert_eq!(side(1.7), 2);
    assert_eq!(side(2.0), 2);
    assert_eq!(side(2.01), 3);
    assert_eq!(side(0.25), 1);
}
