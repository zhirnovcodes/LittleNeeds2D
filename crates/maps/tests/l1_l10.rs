//! L1–L10: the colour pipeline on two layers, the grass and rock passes, presence counting, the static index, the LOD
//! baselines against a whole-map LOD app, the nutrition and the position hash on every level. LOD-on tests use a 512 x 512
//! map, the camera at cell (256, 256) and `lod_settings` (chunk 16, screen 240 x 135): level 3 at 224..288, level 2 at
//! 192..320, level 1 at 128..384, and zone D (level 0 only) outside those.

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, LodState, LodValue, Reduce, Viewport};
use ln_core::{bucket_of, ColorMask, CorePlugin, IVec2, Layer, LayerGroup, Lod, Render, Rgba8, SimTick, Transform2, Vec2, WorldSize};
use maps::{
    rock_bucket, CollisionLayer, ColorMap, ComfortSource, Edible, MapStatic, MapsMetrics, MapsPlugin, NutritionMap, PositionHash,
    Presence32, RockBits, RockColour, StaticBase, StaticIndex,
};

const TICK_NS: u64 = 33_333_334;
const BLUE: Rgba8 = Rgba8::rgb(0, 0, 255);
const GREEN: Rgba8 = Rgba8::rgb(0, 255, 0);
const RED: Rgba8 = Rgba8::rgb(255, 0, 0);
const SILVER: Rgba8 = Rgba8::rgb(180, 190, 200);
const ROCK: Rgba8 = Rgba8::rgb(255, 200, 0);

/// The camera centre (metres) that puts cell 256 at the viewport centre of the 512 x 512 world. floor(25.65 * 10) = 256.
const CAMERA: f32 = 25.65;

/// LOD settings for the 512 world: screen 240 x 135 px at zoom 8 and chunk 16 cells, so the zone windows are A 64,
/// B 128, C 256 cells (A = cells 224..288 around the camera at 256) and zone D exists beyond them.
fn lod_settings() -> LodSettings {
    LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() }
}

/// LOD settings whose screen covers the 512 map at zoom 8: zone A is the whole map, so every cell has every level at
/// shift 0. The baseline the LOD-on app is compared with: level 3 is the same texture over the whole map.
fn whole_map_settings() -> LodSettings {
    LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: (4096, 4096).into(), chunk: 16, ..LodSettings::default() }
}

fn base_app(lod: LodSettings, ws: WorldSize, centre: f32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: 1,
            comfort_offset: 0,
            lod,
            ..MapsPlugin::default()
        })
        .insert_resource(Viewport { centre: Vec2::splat(centre), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
}

fn off_app(ws: WorldSize) -> App {
    base_app(whole_map_settings(), ws, 0.0)
}

fn lod_app(ws: WorldSize) -> App {
    base_app(lod_settings(), ws, CAMERA)
}

fn run(app: &mut App, n: u64) {
    let target = app.world().resource::<SimTick>().0 + n;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn st(app: &App) -> LodState {
    app.world().resource::<LodState>().clone()
}

fn spawn(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, colour: Rgba8) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos: Vec2::new(pos.0, pos.1), size, layer, rot: 0.0 }, Render::new(colour)))
        .id()
}

fn spawn_static(app: &mut App, pos: (f32, f32), size: f32, layer: Layer, colour: Rgba8) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos: Vec2::new(pos.0, pos.1), size, layer, rot: 0.0 }, Render::new(colour), MapStatic))
        .id()
}

/// The colour presence at a cell of `lod` on a group's layer (0 when the cell does not have that level).
fn colour_at(app: &App, g: LayerGroup, lod: Lod, x: i32, y: i32) -> Presence32 {
    let s = st(app);
    let gi = if g == LayerGroup::Lower { 0 } else { 1 };
    app.world().resource::<ColorMap>().layers[gi].get(&s, lod, IVec2::new(x, y)).unwrap_or_default()
}

/// True if no cell of the world (level 3) has the bucket on the group's layer.
fn bucket_absent(app: &App, g: LayerGroup, ws: WorldSize, b: u8) -> bool {
    (0..ws.h as i32).all(|y| (0..ws.w as i32).all(|x| colour_at(app, g, Lod::L3, x, y).get(b) == 0))
}

/// L1: a Ground entity writes Lower only; a Crowd entity writes Higher only.
#[test]
fn l1_ground_writes_lower_only() {
    let ws = WorldSize { w: 32, h: 32 };
    let mut app = off_app(ws);
    spawn(&mut app, (1.05, 1.05), 0.5, Layer::Ground, BLUE);
    spawn(&mut app, (2.05, 1.05), 0.5, Layer::Crowd, RED);
    run(&mut app, 1);
    assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L3, 10, 10).get(bucket_of(BLUE)), 15, "Ground writes Lower");
    assert_eq!(colour_at(&app, LayerGroup::Higher, Lod::L3, 10, 10).get(bucket_of(BLUE)), 0, "Ground must not write Higher");
    assert_eq!(colour_at(&app, LayerGroup::Higher, Lod::L3, 20, 10).get(bucket_of(RED)), 15, "Crowd writes Higher");
    assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L3, 20, 10).get(bucket_of(RED)), 0, "Crowd must not write Lower");
    assert!(bucket_absent(&app, LayerGroup::Higher, ws, bucket_of(BLUE)), "blue appears on Higher somewhere");
    assert!(bucket_absent(&app, LayerGroup::Lower, ws, bucket_of(RED)), "red appears on Lower somewhere");
}

/// L2: a weed cuts what is under it by its hide (0.7) and adds itself. Despawning the weed brings the minnow back.
#[test]
fn l2_grass_cuts_then_adds() {
    let ws = WorldSize { w: 32, h: 32 };
    let mut app = off_app(ws);
    let weed = spawn(&mut app, (1.05, 1.05), 6.0, Layer::HigherGrass, GREEN);
    spawn(&mut app, (1.05, 1.05), 1.0, Layer::Crowd, SILVER);
    spawn(&mut app, (2.05, 1.05), 1.0, Layer::Crowd, SILVER);
    run(&mut app, 1);
    let p = colour_at(&app, LayerGroup::Higher, Lod::L3, 10, 10);
    assert_eq!(p.get(bucket_of(SILVER)), 5, "silver under the weed: ceil(15 x 0.3)");
    assert_eq!(p.get(bucket_of(GREEN)), 15, "the weed adds itself");
    assert_eq!(colour_at(&app, LayerGroup::Higher, Lod::L3, 20, 10).get(bucket_of(SILVER)), 15, "minnow outside the weed");

    app.world_mut().despawn(weed);
    run(&mut app, 1);
    let p = colour_at(&app, LayerGroup::Higher, Lod::L3, 10, 10);
    assert_eq!(p.get(bucket_of(SILVER)), 15, "after despawn, silver is back");
    assert_eq!(p.get(bucket_of(GREEN)), 0, "after despawn, the weed's bit is gone");
}

/// L3: order does not matter. Two overlapping weeds and a minnow, spawned in both orders, give the same texture. The
/// minnow under both weeds keeps ceil(ceil(15 x 0.3) x 0.3) = 2, so grass cuts before it adds, and it adds after the
/// minnow's own pass.
#[test]
fn l3_order_does_not_matter() {
    let ws = WorldSize { w: 32, h: 32 };
    let mut a = off_app(ws);
    spawn(&mut a, (1.05, 1.05), 6.0, Layer::HigherGrass, GREEN);
    spawn(&mut a, (1.25, 1.05), 6.0, Layer::HigherGrass, RED);
    spawn(&mut a, (1.05, 1.05), 1.0, Layer::Crowd, SILVER);
    run(&mut a, 1);

    let mut b = off_app(ws);
    spawn(&mut b, (1.05, 1.05), 1.0, Layer::Crowd, SILVER);
    spawn(&mut b, (1.25, 1.05), 6.0, Layer::HigherGrass, RED);
    spawn(&mut b, (1.05, 1.05), 6.0, Layer::HigherGrass, GREEN);
    run(&mut b, 1);

    let ta = a.world().resource::<ColorMap>().layers[1].level(Lod::L3).to_vec();
    let tb = b.world().resource::<ColorMap>().layers[1].level(Lod::L3).to_vec();
    assert!(ta == tb, "the Higher texture differs with spawn order");
    let p = colour_at(&a, LayerGroup::Higher, Lod::L3, 10, 10);
    assert_eq!(p.get(bucket_of(SILVER)), 2, "silver under two weeds");
    assert_eq!(p.get(bucket_of(GREEN)), 15, "green");
    assert_eq!(p.get(bucket_of(RED)), 15, "red");
}

/// The grey bucket the rock pass gives a level-3 texel (its centre cell).
fn grey_at(x: i32, y: i32) -> u8 {
    rock_bucket(&RockColour::default(), Vec2::new(x as f32 + 0.5, y as f32 + 0.5))
}

/// L4: a Ground rock replaces every colour under it (grass included) on Lower only, with its grey bucket (the Perlin
/// shade of the cell, not the rock's own colour). A Crowd minnow over it stays.
#[test]
fn l4_rock_replaces_in_its_layer_only() {
    let ws = WorldSize { w: 32, h: 32 };
    for (x, y) in [(5, 5), (4, 4)] {
        let b = grey_at(x, y);
        assert_eq!(b % 8, ln_core::GREY_COLUMN, "rock bucket is grey");
        assert!(b != bucket_of(BLUE) && b != bucket_of(GREEN), "test colours must differ from the grey");
    }
    let mut app = off_app(ws);
    spawn_static(&mut app, (0.55, 0.55), 3.0, Layer::Ground, ROCK);
    spawn(&mut app, (0.55, 0.55), 1.0, Layer::Ground, BLUE);
    spawn(&mut app, (0.55, 0.55), 3.0, Layer::LowerGrass, GREEN);
    spawn(&mut app, (0.55, 0.55), 1.0, Layer::Crowd, SILVER);
    spawn(&mut app, (0.85, 0.55), 1.0, Layer::Ground, BLUE);
    run(&mut app, 1);

    let lower = colour_at(&app, LayerGroup::Lower, Lod::L3, 5, 5);
    assert_eq!(lower.mask(), ColorMask::from_bucket(grey_at(5, 5)), "the rock replaces the snail and the algae");
    assert_eq!(lower.get(grey_at(5, 5)), 15, "the rock's presence");
    assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L3, 4, 4).mask(), ColorMask::from_bucket(grey_at(4, 4)), "rock cell with no snail");
    assert_eq!(colour_at(&app, LayerGroup::Higher, Lod::L3, 5, 5).get(bucket_of(SILVER)), 15, "the Crowd minnow over the rock stays");
    assert!(colour_at(&app, LayerGroup::Higher, Lod::L3, 5, 5).mask().0 & ColorMask::from_bucket(grey_at(5, 5)).0 == 0, "no rock on Higher");
    let next = colour_at(&app, LayerGroup::Lower, Lod::L3, 8, 5);
    assert_eq!(next.mask(), ColorMask::from_bucket(bucket_of(BLUE)), "a snail next to the rock is unchanged, no rock there");
    assert_eq!(next.get(bucket_of(BLUE)), 15, "a snail next to the rock is unchanged");
}

/// L5: presence counts the share of the texel, rounded up. In zone D a 1-cell entity gives its level-0 texel 1 (ceil
/// 15/64), a 4 x 4 entity covering a quarter of one gives 4 (ceil 3.75), and a Mean of [15, 0, 0, 0] gives 4.
#[test]
fn l5_presence_counts_the_share_rounded_up() {
    let ws = WorldSize { w: 512, h: 512 };
    let mut app = lod_app(ws);
    spawn(&mut app, (48.65, 48.65), 0.5, Layer::Ground, BLUE);
    spawn(&mut app, (48.95, 48.95), 4.0, Layer::Ground, GREEN);
    run(&mut app, 1);
    assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L0, 486, 486).get(bucket_of(BLUE)), 1, "1 cell of 64");
    assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L0, 488, 488).get(bucket_of(GREEN)), 4, "16 cells of 64 = 3.75 up");

    let mut p = Presence32::default();
    p.add(bucket_of(BLUE), 15);
    let mean = Presence32::reduce(Reduce::Mean, [p, Presence32::default(), Presence32::default(), Presence32::default()]);
    assert_eq!(mean.get(bucket_of(BLUE)), 4, "Mean of [15, 0, 0, 0]");
}

/// L6: a static spanning cells 4..24 in both axes is listed in exactly the level-0 texels 0..=2 on each axis (3 x 3
/// texels). Nine tiny statics in one texel with 8 inline slots: one overflows, and all nine are returned.
#[test]
fn l6_static_index_lists_and_overflows() {
    let mut app = off_app(WorldSize::V0);
    spawn_static(&mut app, (1.35, 1.35), 20.0, Layer::Ground, ROCK);
    run(&mut app, 1);
    let index = app.world().resource::<StaticIndex>();
    let mut out = Vec::new();
    for ty in 0..=3 {
        for tx in 0..=3 {
            index.ids_in_texel(IVec2::new(tx, ty), &mut out);
            let listed = !out.is_empty();
            assert_eq!(listed, tx <= 2 && ty <= 2, "texel ({tx},{ty}) listing");
        }
    }

    let mut app = off_app(WorldSize::V0);
    for _ in 0..9 {
        spawn_static(&mut app, (0.15, 0.15), 0.25, Layer::Ground, ROCK);
    }
    run(&mut app, 1);
    let index = app.world().resource::<StaticIndex>();
    index.ids_in_texel(IVec2::new(0, 0), &mut out);
    assert_eq!(index.overflowed, 1, "9 statics in 8 slots: one overflows");
    assert_eq!(out.len(), 9, "all nine are returned");
    assert_eq!(app.world().resource::<MapsMetrics>().static_overflow, 1, "the metric counts the overflow");
}

/// L7: when the camera moves one chunk, the newly exposed chunk's comfort at level 3 equals a whole-map app's, cell for
/// cell, and the rock bits equal the whole-map app's and do not change with the camera. Statics sit around the exposed
/// column, and their comfort rings spill into it.
#[test]
fn l7_exposed_chunk_equals_full_resolution() {
    let ws = WorldSize { w: 512, h: 512 };
    let place = |app: &mut App| {
        for j in 0..6 {
            for i in 0..10 {
                let pos = (((272 + i * 3) as f32) * 0.1 + 0.05, ((226 + j * 10) as f32) * 0.1 + 0.05);
                let layer = if (i + j) % 2 == 0 { Layer::Ground } else { Layer::Crowd };
                let colour = if i % 2 == 0 { ROCK } else { SILVER };
                let e = spawn_static(app, pos, 2.0 + (i % 3) as f32, layer, colour);
                if j % 2 == 0 {
                    app.world_mut().entity_mut(e).insert(ComfortSource::new(0.3));
                }
            }
        }
    };
    let mut off = off_app(ws);
    place(&mut off);
    run(&mut off, 1);

    let mut on = lod_app(ws);
    place(&mut on);
    run(&mut on, 1);
    let bits_before = on.world().resource::<RockBits>().layers.clone();
    // One chunk (16 cells) to the right: the window moves from x 224..288 to 240..304.
    on.insert_resource(Viewport { centre: Vec2::new(CAMERA + 1.6, CAMERA), size_m: Vec2::ZERO, zoom: 8.0 });
    run(&mut on, 1);

    let s_on = st(&on);
    let s_off = st(&off);
    let comf_on = &on.world().resource::<StaticBase>().comfort;
    let comf_off = &off.world().resource::<StaticBase>().comfort;
    let (bits_on, bits_off) = (on.world().resource::<RockBits>(), off.world().resource::<RockBits>());
    assert!(bits_on.layers == bits_before, "the rock bits do not change when the camera moves");
    assert!(bits_on.layers == bits_off.layers, "the rock bits equal the whole-map app's");
    let mut checked = 0;
    for y in 224..288 {
        for x in 288..304 {
            let c = IVec2::new(x, y);
            for g in 0..2 {
                let ca = comf_on[g].get(&s_on, maps::ComfortMap::level_at(&s_on, c), c).unwrap();
                let cb = comf_off[g].get(&s_off, maps::ComfortMap::level_at(&s_off, c), c).unwrap();
                assert_eq!(ca, cb, "comfort {g} at {c}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 16 * 64, "the whole exposed column was compared");
    assert!(
        [LayerGroup::Lower, LayerGroup::Higher]
            .iter()
            .any(|&g| (224..288).any(|y| (288..304).any(|x| bits_off.get(g, IVec2::new(x, y))))),
        "the test area must contain rocks"
    );
}

/// L8: in zone D the rock pass uses the 8 x 8 count of rock bits: the colour texel keeps 1 - count/64 of what is under
/// it and gets its grey bucket at ceil(15 x count/64). The level-0 comfort baseline is the mean of the full-resolution
/// one within 1e-6. A snail under the rock area shows how much is kept.
#[test]
fn l8_level0_baseline_is_the_reduce_of_full_resolution() {
    let ws = WorldSize { w: 512, h: 512 };
    let place = |app: &mut App| {
        // Zone D (cells 48..64 are 150+ cells from the camera at 256): the texels 6..=7 of level 0.
        spawn_static(app, (5.4, 5.4), 12.0, Layer::Ground, ROCK);
        spawn_static(app, (6.2, 5.6), 3.0, Layer::Ground, BLUE);
        // A moving snail (24 cells around cell 56) covering texels (6..=7, 6..=7) fully: presence 15 before the rocks.
        spawn(app, (5.6, 5.6), 24.0, Layer::Ground, RED);
        let e = spawn_static(app, (5.9, 6.3), 2.0, Layer::Ground, GREEN);
        app.world_mut().entity_mut(e).insert(ComfortSource::new(0.6));
    };
    let mut off = off_app(ws);
    place(&mut off);
    run(&mut off, 1);
    let mut on = lod_app(ws);
    place(&mut on);
    run(&mut on, 1);

    let s_on = st(&on);
    let base_on = on.world().resource::<StaticBase>();
    let bits = off.world().resource::<RockBits>();
    // The full-resolution comfort, cell by cell: the only source is GREEN (0.6, footprint fp), which gives 0.6 on its
    // footprint and half of it on the 1-cell ring. The rocks and the blue have no comfort.
    let fp = maps::footprint_raw(Vec2::new(5.9, 6.3), 2.0);
    let cell_comfort = |c: IVec2| {
        if fp.contains(c.x, c.y) {
            0.6
        } else if fp.expand(1).contains(c.x, c.y) {
            0.3
        } else {
            0.0
        }
    };
    let mut partial = 0;
    for ty in 6..=7 {
        for tx in 6..=7 {
            let t = IVec2::new(tx, ty);
            let r = Lod::L0.texel_rect(t);
            let c0 = IVec2::new(r.x0, r.y0);
            let g = 0usize;
            {
                let mut comf_sum = 0.0f32;
                let mut count = 0u32;
                for y in r.y0..r.y1 {
                    for x in r.x0..r.x1 {
                        let c = IVec2::new(x, y);
                        count += bits.get(LayerGroup::Lower, c) as u32;
                        comf_sum += cell_comfort(c);
                    }
                }
                assert_eq!(on.world().resource::<RockBits>().count(LayerGroup::Lower, Lod::L0, t), count, "bit count of texel {t}");
                assert!(count > 0, "texel {t} must have rock");
                if count < 64 {
                    partial += 1;
                }
                let p = colour_at(&on, LayerGroup::Lower, Lod::L0, c0.x, c0.y);
                let grey = rock_bucket(&RockColour::default(), Vec2::new(r.x0 as f32 + 4.0, r.y0 as f32 + 4.0));
                assert_eq!(p.get(grey) as u32, (15 * count).div_ceil(64), "grey presence in texel {t}");
                let mut snail = Presence32::default();
                snail.add(bucket_of(RED), 15);
                snail.scale(1.0 - count as f32 / 64.0);
                assert_eq!(p.get(bucket_of(RED)), snail.get(bucket_of(RED)), "snail kept 1 - {count}/64 in texel {t}");
                let comf_got = base_on.comfort[g].get(&s_on, Lod::L0, c0).unwrap();
                assert!((comf_got - comf_sum / 64.0).abs() <= 1e-6, "comfort {comf_got} vs {} in texel {t}", comf_sum / 64.0);
            }
        }
    }
    assert!(partial > 0, "at least one texel must be partly rock");
}

/// L9: an entity writes its hi level only, and the hash finds it at each of its levels. A 1-cell edible of 2.0 at
/// (248, 248): level 3 = 2.0, and levels 2, 1, 0 = 2.0 after the Sum. At (54, 54), zone D: level 0 = 2.0 and

/// level 3 is None.
#[test]
fn l9_entity_writes_hi_level_and_hash_finds_it_at_each_level() {
    let ws = WorldSize { w: 512, h: 512 };
    let mut app = lod_app(ws);
    let near = app.world_mut().spawn((Transform2 { pos: Vec2::new(24.85, 24.85), size: 0.5, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: 2.0 })).id();
    let far = app.world_mut().spawn((Transform2 { pos: Vec2::new(5.45, 5.45), size: 0.5, layer: Layer::Ground, rot: 0.0 }, Edible { nutrition: 2.0 })).id();
    run(&mut app, 1);

    let s = st(&app);
    let food = app.world().resource::<NutritionMap>();
    let c = IVec2::new(248, 248);
    assert_eq!(food.layers[0].get(&s, Lod::L3, c), Some(2.0), "level 3");
    for k in [Lod::L2, Lod::L1, Lod::L0] {
        assert_eq!(food.layers[0].get(&s, k, c), Some(2.0), "level {k:?} after the Sum");
    }
    let d = IVec2::new(54, 54);
    assert_eq!(food.layers[0].get(&s, Lod::L0, d), Some(2.0), "zone D level 0");
    assert_eq!(food.layers[0].get(&s, Lod::L3, d), None, "zone D has no level 3");
    assert!((food.read(&s, CollisionLayer::Ground, d) - 2.0).abs() <= 1e-6, "read falls back to the finest level the cell has");

    let hash = app.world().resource::<PositionHash>();
    let layer = hash.layer(Layer::Ground).unwrap();
    let mut buf = Vec::new();
    let find = |idx: &Vec<u32>, e: Entity| idx.iter().any(|&i| layer.entry(i).entity == e);
    for k in [Lod::L3, Lod::L2, Lod::L1, Lod::L0] {
        let texel = k.texel_of(c);
        layer.in_texel(k, texel, &mut buf);
        assert!(find(&buf, near), "the hash misses the entity at level {k:?}");
        layer.in_texel(k, texel + IVec2::new(1, 0), &mut buf);
        assert!(!find(&buf, near), "a neighbour texel at level {k:?} holds the entity");
    }
    layer.in_texel(Lod::L0, Lod::L0.texel_of(d), &mut buf);
    assert!(find(&buf, far), "the hash misses the zone D entity");
}

/// L10: a whole-map LOD app has level 3 over the whole map, and the M1 picture holds through the level-3 read.
#[test]
fn l10_whole_map_level_3_covers_the_map() {
    let ws = WorldSize { w: 32, h: 32 };
    let mut app = off_app(ws);
    spawn(&mut app, (1.05, 1.05), 0.5, Layer::Crowd, BLUE);
    spawn(&mut app, (1.05, 1.05), 0.5, Layer::Crowd, RED);
    run(&mut app, 1);
    let map: &ColorMap = app.world().resource::<ColorMap>();
    assert!(map.layers[1].side(Lod::L3).x >= ws.w, "level 3 covers the map");
    let p = colour_at(&app, LayerGroup::Higher, Lod::L3, 10, 10);
    assert!(p.get(bucket_of(BLUE)) == 15 && p.get(bucket_of(RED)) == 15, "M1 through the level-3 read");
}

/// L11: a coarser texel mixes its 2 x 2 finer ones in equal shares, 25 % each, down the whole chain. Comfort is their exact
/// mean. Colour is the mean presence of each bucket, rounded up to a whole fifteenth. Three colours and an empty cell in
/// one block: each colour has 4 of 15 one level down.
#[test]
fn l11_lower_levels_mix_a_quarter_of_each_finer_texel() {
    let mut app = lod_app(WorldSize { w: 512, h: 512 });
    for (x, y, c, v) in [(240, 240, RED, 1.0), (241, 240, GREEN, -0.5), (240, 241, BLUE, 0.25), (253, 246, RED, 0.75), (259, 261, SILVER, -1.0)] {
        let e = spawn(&mut app, (x as f32 / 10.0 + 0.05, y as f32 / 10.0 + 0.05), 0.5, Layer::Ground, c);
        app.world_mut().entity_mut(e).insert(ComfortSource::new(v));
    }
    run(&mut app, 1);
    for c in [RED, GREEN, BLUE] {
        assert_eq!(colour_at(&app, LayerGroup::Lower, Lod::L2, 240, 240).get(bucket_of(c)), 4, "L11: one colour of four cells");
    }
    let s = st(&app);
    let comfort = &app.world().resource::<maps::ComfortMap>().layers[CollisionLayer::Ground as usize];
    for k in [Lod::L2, Lod::L1, Lod::L0] {
        let (fine, n) = (Lod(k.0 + 1), k.cells_per_texel() as i32);
        for y in (232..264).step_by(n as usize) {
            for x in (232..264).step_by(n as usize) {
                let four = [(0, 0), (n / 2, 0), (0, n / 2), (n / 2, n / 2)].map(|(i, j)| IVec2::new(x + i, y + j));
                // Comfort has levels 0 and 1 only: its mix is checked at level 0 from level 1.
                if k == Lod::L0 {
                    let want = four.iter().map(|&c| comfort.get(&s, fine, c).unwrap()).sum::<f32>() / 4.0;
                    let got = comfort.get(&s, k, IVec2::new(x, y)).unwrap();
                    assert!((got - want).abs() <= 1e-6, "L11 comfort {k:?} ({x}, {y}): {got}, want {want}");
                }
                let p = colour_at(&app, LayerGroup::Lower, k, x, y);
                for b in 0..32u8 {
                    let sum: u32 = four.iter().map(|c| colour_at(&app, LayerGroup::Lower, fine, c.x, c.y).get(b) as u32).sum();
                    assert_eq!(p.get(b) as u32, sum.div_ceil(4), "L11 colour {k:?} ({x}, {y}) bucket {b}");
                }
            }
        }
    }
}

/// L12: the kept grass and rock maps stay equal to a fresh app's, on every level, after a plant and a rock are added,
/// changed or removed, and after the camera moves. The first app lives through the changes; the second starts with them.
#[test]
fn l12_kept_maps_equal_a_fresh_fill() {
    let ws = WorldSize { w: 512, h: 512 };
    // Near the camera (full detail), across a chunk border, and far away (level 0).
    let spots = [(24.85, 24.85), (26.35, 26.35), (5.45, 5.45), (40.05, 10.05)];
    let plant = |app: &mut App, p: (f32, f32), size: f32, colour: Rgba8, food: f32| {
        let e = spawn_static(app, p, size, Layer::LowerGrass, colour);
        app.world_mut().entity_mut(e).insert((Edible { nutrition: food }, ComfortSource::new(0.5)));
        e
    };
    let common = |app: &mut App| {
        for p in spots {
            spawn(app, (p.0 + 0.3, p.1 + 0.2), 3.0, Layer::Ground, RED);
            spawn_static(app, (p.0 + 1.0, p.1), 5.0, Layer::Ground, ROCK);
        }
    };
    let mut lived = lod_app(ws);
    common(&mut lived);
    let mut kept = Vec::new();
    for p in spots {
        let eaten = plant(&mut lived, p, 6.0, GREEN, 9.0);
        let grown = plant(&mut lived, (p.0 - 0.5, p.1), 3.0, GREEN, 4.0);
        let rock = spawn_static(&mut lived, (p.0, p.1 + 0.6), 4.0, Layer::Ground, ROCK);
        kept.push((eaten, grown, rock));
    }
    run(&mut lived, 1);
    for (eaten, grown, rock) in kept {
        lived.world_mut().despawn(eaten);
        lived.world_mut().despawn(rock);
        lived.world_mut().get_mut::<Transform2>(grown).unwrap().size = 7.0;
        lived.world_mut().get_mut::<Edible>(grown).unwrap().nutrition = 6.5;
        *lived.world_mut().get_mut::<Render>(grown).unwrap() = Render::new(BLUE);
    }
    let moved = Viewport { centre: Vec2::new(CAMERA + 1.6, CAMERA), size_m: Vec2::ZERO, zoom: 8.0 };

    for p in spots {
        plant(&mut lived, (p.0, p.1 - 0.9), 2.0, SILVER, 3.0);
    }
    lived.insert_resource(moved);
    run(&mut lived, 1);

    let mut fresh = lod_app(ws);
    fresh.insert_resource(moved);
    common(&mut fresh);
    for p in spots {
        plant(&mut fresh, (p.0 - 0.5, p.1), 7.0, BLUE, 6.5);
        plant(&mut fresh, (p.0, p.1 - 0.9), 2.0, SILVER, 3.0);
    }
    run(&mut fresh, 2);

    let s = st(&lived);
    assert!(s.levels == st(&fresh).levels, "both cameras are at the same place");
    let (a, b) = (lived.world(), fresh.world());
    let mut seen = [0; 4];
    for p in spots {
        let c = IVec2::new((p.0 * 10.0) as i32, (p.1 * 10.0) as i32);
        for y in c.y - 24..c.y + 24 {
            for x in c.x - 24..c.x + 24 {
                let cell = IVec2::new(x, y);
                for k in Lod::ALL.into_iter().filter(|&k| s.has(k, cell)) {
                    for g in 0..2 {
                        let colour = |w: &bevy_ecs::world::World| w.resource::<ColorMap>().layers[g].get(&s, k, cell).unwrap();
                        assert_eq!(colour(a), colour(b), "colour, group {g}, {k:?}, {cell}");
                        let food = |w: &bevy_ecs::world::World| w.resource::<NutritionMap>().layers[g].get(&s, k, cell).unwrap();
                        assert!((food(a) - food(b)).abs() < 1e-4, "food, group {g}, {k:?}, {cell}");
                        // Comfort has levels 0 and 1 only: it is compared where it is stored, at most level 1.
                        let comfort = |w: &bevy_ecs::world::World| w.resource::<maps::ComfortMap>().layers[g].get(&s, k.min(maps::COMFORT_TOP), cell).unwrap();
                        if k <= maps::COMFORT_TOP {
                            assert!((comfort(a) - comfort(b)).abs() < 1e-4, "comfort, group {g}, {k:?}, {cell}");
                        }
                        seen[k.0 as usize] += (food(a) > 0.0) as u32;
                    }
                }
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 0), "food was compared on every level: {seen:?}");
}
