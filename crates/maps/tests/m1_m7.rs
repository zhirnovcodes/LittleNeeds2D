//! M1–M7, LOD on with the default settings (a world smaller than the screen: zone A is the whole map, so level 3 is the whole map). Scenario functions take &mut App so a shared test bed can
//! run them too. M4 needs the testkit world builder, which the dev-dependency on this crate turns on.
//! The grass part of v0's M2 moved to L2 (presence under a weed is a level rule too, but its cut is checked there).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::LodState;
use ln_core::{bucket_of, ColorMask, ColorRange, CorePlugin, HueSpan, IVec2, Layer, LayerGroup, Lod, Render, Rgba8, SimRng, SimTick, Transform2, Vec2};
use maps::testkit::spawn_random;
use maps::{
    footprint, side, ColorMap, ComfortMap, ComfortSource, CollisionLayer, FillMode, MapsPlugin, Presence32, PositionHash,
    RockBits, RockColour, TexRect, WorldSize,
};

/// One tick per app.update(): 33,333,334 ns is just over 1/30 s, so the overstep never adds a second tick.
const TICK_NS: u64 = 33_333_334;

const BLUE: Rgba8 = Rgba8::rgb(0, 0, 255);
const RED: Rgba8 = Rgba8::rgb(255, 0, 0);
const GREEN: Rgba8 = Rgba8::rgb(0, 255, 0);
const SILVER: Rgba8 = Rgba8::rgb(180, 190, 200);

/// Headless app: Bevy's clock, core, maps (default LOD), one tick per update.
pub fn app_with(size: WorldSize, comfort_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size,
            comfort_every,
            comfort_offset: 0,
            ..MapsPlugin::default()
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

/// The colour presence of a cell on a group's layer, at the cell's hi level.
pub fn colour(app: &App, g: LayerGroup, x: i32, y: i32) -> Presence32 {
    let st = app.world().resource::<LodState>();
    app.world().resource::<ColorMap>().at(st, g, IVec2::new(x, y))
}

/// The comfort of a cell on a collision layer (clamped read).
pub fn comfort(app: &App, cl: CollisionLayer, x: i32, y: i32) -> f32 {
    let st = app.world().resource::<LodState>();
    app.world().resource::<ComfortMap>().read(st, cl, IVec2::new(x, y))
}

fn spawn(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, colour: Rgba8) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 {
                pos: Vec2::new(pos.0, pos.1),
                size,
                layer,
                rot: 0.0,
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
                rot: 0.0,
            },
            ComfortSource::new(value),
        ))
        .id()
}

/// M1: two entities in one cell both get their presence bit; each is 15 (one cell of one cell).
pub fn m1_two_in_one_cell(app: &mut App) {
    spawn(app, (1.05, 1.05), 0.5, Layer::Crowd, BLUE);
    spawn(app, (1.05, 1.05), 0.5, Layer::Crowd, RED);
    run_ticks(app, 1);
    let p = colour(app, LayerGroup::Higher, 10, 10);
    assert_eq!(p.get(bucket_of(BLUE)), 15, "blue presence");
    assert_eq!(p.get(bucket_of(RED)), 15, "red presence");
    assert_eq!(p.mask(), ColorMask::from_bucket(bucket_of(BLUE)).with(bucket_of(RED)), "exactly the two buckets");
    assert_eq!(colour(app, LayerGroup::Lower, 10, 10), Presence32::default(), "Crowd must not reach the Lower layer");
}

/// M2 (the non-grass part): a minnow outside a weed shows its own bit on the Higher layer; the Lower layer holds
/// no Crowd entity. The weed's cut is L2.
pub fn m2_minnow_outside_weed(app: &mut App) {
    spawn(app, (1.05, 1.05), 6.0, Layer::HigherGrass, GREEN);
    spawn(app, (1.05, 1.05), 1.0, Layer::Crowd, SILVER);
    spawn(app, (2.05, 1.05), 1.0, Layer::Crowd, SILVER);
    run_ticks(app, 1);

    assert_eq!(colour(app, LayerGroup::Higher, 20, 10).mask(), ColorMask::from_bucket(bucket_of(SILVER)), "minnow outside the weed");
    assert_eq!(colour(app, LayerGroup::Lower, 10, 10), Presence32::default(), "the Lower layer must not see Crowd entities");

    // The scanner's range test: a bright-green range and a grey-only range, turned into masks once.
    let st = app.world().resource::<LodState>().clone();
    let map = app.world().resource::<ColorMap>();
    let greens = ColorRange { hue: Some(HueSpan { min: 400, max: 620 }), val_min: 192, val_max: 255, include_grey: false }.to_mask();
    let greys = ColorRange { hue: None, val_min: 0, val_max: 255, include_grey: true }.to_mask();
    assert!(map.presence(&st, LayerGroup::Higher, IVec2::new(10, 10), greens) > 0, "the weed's green is on the Higher layer");
    assert_eq!(map.presence(&st, LayerGroup::Higher, IVec2::new(20, 10), greens), 0, "no green where there is no weed");
    assert!(map.presence(&st, LayerGroup::Higher, IVec2::new(20, 10), greys) > 0, "the minnow's grey is on the layer");
}

/// M3: 100 entities in one cell are all found, none twice; then 500 random entities on 256 x 160.
pub fn m3_hash_keeps_everyone(app: &mut App) {
    let spawned: HashSet<Entity> = (0..100).map(|_| spawn(app, (1.05, 1.05), 0.25, Layer::Ground, BLUE)).collect();
    run_ticks(app, 1);
    {
        let hash = app.world().resource::<PositionHash>();
        let layer = hash.layer(Layer::Ground).expect("Ground is hashed");
        let mut cell_hits = Vec::new();
        layer.in_texel(Lod::L3, IVec2::new(10, 10), &mut cell_hits);
        assert_eq!(cell_hits.len(), 100, "cell (10,10) must hold 100 slots");
        let cell: HashSet<Entity> = cell_hits.iter().map(|&i| layer.entry(i).entity).collect();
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

        let mut seen = Vec::new();
        let mut buf = Vec::new();
        for y in 0..WorldSize::V0.h as i32 {
            for x in 0..WorldSize::V0.w as i32 {
                h.in_texel(Lod::L3, IVec2::new(x, y), &mut buf);
                for &i in &buf {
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

/// M4: tile-phase fill and a plain loop give the same colour and comfort textures, and the same hash cells, over 300
/// random entities with oversize and statics. Every bucket with presence has a covering entity of its group.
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

    // Every bucket in a texel's presence must be the bucket of an entity covering that texel (footprint-wise), or the
    // grey rock shade where the rock bits are set.
    let mut covering: HashMap<(usize, u32, u32), ColorMask> = HashMap::new();
    let mut q = phased.world_mut().query::<(&Transform2, &Render)>();
    for (t, r) in q.iter(phased.world()) {
        let g = match t.layer.group() {
            LayerGroup::Lower => 0usize,
            LayerGroup::Higher => 1usize,
        };
        let fp = footprint(t.pos, t.size, ws);
        for (x, y) in fp.cells() {
            *covering.entry((g, x as u32, y as u32)).or_default() |= ColorMask::from_bucket(r.bucket());
        }
    }

    let bits = phased.world().resource::<RockBits>();
    let rc = *phased.world().resource::<RockColour>();
    for (g, group) in [(0usize, LayerGroup::Lower), (1, LayerGroup::Higher)] {
        for y in 0..ws.h {
            for x in 0..ws.w {
                if bits.get(group, IVec2::new(x as i32, y as i32)) {
                    let grey = maps::rock_bucket(&rc, Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
                    *covering.entry((g, x, y)).or_default() |= ColorMask::from_bucket(grey);
                }
            }
        }
    }
    let (pm, qm) = (phased.world().resource::<ColorMap>(), plain.world().resource::<ColorMap>());
    for g in 0..2 {
        assert!(pm.layers[g].level(Lod::L3) == qm.layers[g].level(Lod::L3), "seed {seed}: colour of group {g} differs");
        for y in 0..ws.h {
            for x in 0..ws.w {
                let p = pm.layers[g].texel_ref(Lod::L3, IVec2::new(x as i32, y as i32));
                let allowed = covering.get(&(g, x, y)).copied().unwrap_or(ColorMask::EMPTY);
                assert_eq!(p.mask().intersect(allowed), p.mask(), "seed {seed}: group {g} texel ({x},{y}) has a bucket nothing covers");
            }
        }
    }

    let (pc, qc) = (phased.world().resource::<ComfortMap>(), plain.world().resource::<ComfortMap>());
    for c in 0..2 {
        for (a, b) in pc.layers[c].level(Lod::L3).iter().zip(qc.layers[c].level(Lod::L3)) {
            assert!((a - b).abs() <= 1e-5, "seed {seed}: comfort {c}: {a} vs {b}");
        }
    }

    let (ph, qh) = (phased.world().resource::<PositionHash>(), plain.world().resource::<PositionHash>());
    let mut buf_a = Vec::new();
    let mut buf_b = Vec::new();
    for l in 0..2 {
        let layer = if l == 0 { Layer::Ground } else { Layer::Crowd };
        for y in 0..ws.h as i32 {
            for x in 0..ws.w as i32 {
                ph.layer(layer).unwrap().in_texel(Lod::L3, IVec2::new(x, y), &mut buf_a);
                qh.layer(layer).unwrap().in_texel(Lod::L3, IVec2::new(x, y), &mut buf_b);
                let a: HashSet<Entity> = buf_a.iter().map(|&i| ph.layer(layer).unwrap().entry(i).entity).collect();
                let b: HashSet<Entity> = buf_b.iter().map(|&i| qh.layer(layer).unwrap().entry(i).entity).collect();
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
    for y in 7..27 {
        for x in 7..27 {
            assert!(
                colour(&app, LayerGroup::Higher, x, y).get(bucket_of(BLUE)) > 0,
                "texel ({x},{y}) of the size-20 object lacks its presence"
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
    // +0.5, size 2 at (1.05, 1.05): the cells hold 0.5 on the 2 x 2 footprint and 0.25 on the ring. Comfort is stored at
    // level 1, so each level-1 texel (4 x 4 cells) holds the mean of its cells.
    let cell_value = |x: i32, y: i32| {
        if (10..12).contains(&x) && (10..12).contains(&y) {
            0.5
        } else if (9..=12).contains(&x) && (9..=12).contains(&y) {
            0.25
        } else {
            0.0
        }
    };
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::Ground, 0.5);
    run_ticks(&mut app, 1);
    for y in 0..16i32 {
        for x in 0..16i32 {
            let (bx, by) = (x.div_euclid(4) * 4, y.div_euclid(4) * 4);
            let mut want = 0.0f32;
            for j in by..by + 4 {
                for i in bx..bx + 4 {
                    want += cell_value(i, j);
                }
            }
            let want = want / 16.0;
            let got = comfort(&app, CollisionLayer::Ground, x, y);
            assert!((got - want).abs() <= 1e-6, "spread at ({x},{y}): {got}, want {want}");
        }
    }

    // -0.5: the level-1 texel of the core (cells 8..=11) holds (4 x -0.5 + 5 x -0.25) / 16 = -3.25 / 16. Cells 9 and 10
    // share it.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::Ground, -0.5);
    run_ticks(&mut app, 1);
    let want = -(4.0 * 0.5 + 5.0 * 0.25) / 16.0;
    assert!((comfort(&app, CollisionLayer::Ground, 10, 10) - want).abs() <= 1e-6, "negative source core texel");
    assert!((comfort(&app, CollisionLayer::Ground, 9, 9) - want).abs() <= 1e-6, "negative source ring texel");

    // Four +1.0 sources on one texel: each adds (1 + 8 x 0.5) / 16 = 5/16 to its level-1 texel, so the raw sum is 1.25.
    // Read clamps to 1.0.
    let mut app = app_with(WorldSize::V0, 1);
    for _ in 0..4 {
        spawn_comfort(&mut app, (1.05, 1.05), 1.0, Layer::Ground, 1.0);
    }
    run_ticks(&mut app, 1);
    assert_eq!(comfort(&app, CollisionLayer::Ground, 10, 10), 1.0, "read must clamp");
    let st = app.world().resource::<LodState>().clone();
    let raw = app.world().resource::<ComfortMap>().layers[0].get(&st, Lod::L1, IVec2::new(10, 10)).unwrap();
    assert!((raw - 1.25).abs() <= 1e-6, "raw sum must not clamp");

    // Source at (0, 0): the ring is clipped at the world edge, no panic.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (0.0, 0.0), 3.0, Layer::Ground, 0.5);
    run_ticks(&mut app, 1);
    // The source (size 3 centred on cell 0) keeps only its cells 0..=1 in the world: 4 cells at 0.5. Its ring inside the
    // world is 5 cells at 0.25 (x or y = 2). All of them share level-1 texel (0, 0): (4 x 0.5 + 5 x 0.25) / 16.
    let texel0 = (4.0 * 0.5 + 5.0 * 0.25) / 16.0;
    assert!((comfort(&app, CollisionLayer::Ground, 1, 1) - texel0).abs() <= 1e-6, "clipped source core texel");
    assert!((comfort(&app, CollisionLayer::Ground, 2, 2) - texel0).abs() <= 1e-6, "clipped source texel, same texel");

    // A LowerGrass source writes the Ground map.
    let mut app = app_with(WorldSize::V0, 1);
    spawn_comfort(&mut app, (1.05, 1.05), 2.0, Layer::LowerGrass, 0.5);
    run_ticks(&mut app, 1);
    // Level-1 texel (2, 2) of the 2 x 2 grass source: (4 x 0.5 + 5 x 0.25) / 16, as for a moving source.
    assert!((comfort(&app, CollisionLayer::Ground, 10, 10) - (4.0 * 0.5 + 5.0 * 0.25) / 16.0).abs() <= 1e-6, "grass comfort must reach Ground");
    assert_eq!(comfort(&app, CollisionLayer::Crowd, 10, 10), 0.0, "grass comfort must not reach Crowd");
}

#[test]
fn m1_two_in_one_cell_test() {
    m1_two_in_one_cell(&mut app_with(WorldSize { w: 32, h: 32 }, 15));
}

#[test]
fn m2_minnow_outside_weed_test() {
    m2_minnow_outside_weed(&mut app_with(WorldSize { w: 32, h: 32 }, 15));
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
