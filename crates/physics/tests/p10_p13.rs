//! P10–P14: facing, push-out at a coarse level, the moving density chain, static max plus moving mean, and the push-out
//! formula at every texel. Each test runs at most 3 ticks after set-up (P14 none). P10 is LOD off; P11–P15 are LOD on (512 x 512 map, zoom 8, camera at cell 256).

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, LodState, Viewport};
use ln_core::{CorePlugin, IVec2, Layer, LayerGroup, Lod, SimTick, Transform2, Vec2, WorldSize};
use maps::{CollisionLayer, CollisionMask, DensityMap, MapsPlugin, PushOutMap, StaticBase};
use physics::push_out::push_out_level;
use physics::scenario::spawn_rock;
use physics::{Dynamic, PhysicsConfig, PhysicsPlugin, RigidBody};

const TICK_NS: u64 = 33_333_334;
/// The camera centre (metres) of the 512 x 512 LOD maps: cell 256.
const CAMERA: f32 = 25.65;

/// LOD settings for the 512 world: screen 240 x 135 px at zoom 8 and chunk 16 cells (zone A 64, B 128, C 256 cells).
fn lod_settings(enabled: bool) -> LodSettings {
    LodSettings { enabled, zoom_min: 8.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() }
}

fn app(lod: bool, ws: WorldSize, cfg: PhysicsConfig) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: ws,
            comfort_every: 1,
            comfort_offset: 0,
            lod: lod_settings(lod),
            ..MapsPlugin::default()
        })
        .add_plugins(PhysicsPlugin { config: cfg })
        .insert_resource(Viewport { centre: Vec2::splat(if lod { CAMERA } else { 0.0 }), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app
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

/// A moving body with no intent: density `d`, size `size` cells, at `pos` metres.
fn body(app: &mut App, pos: Vec2, size: f32, d: f32, velocity: Vec2, rot: f32) -> Entity {
    app.world_mut()
        .spawn((
            Transform2 { pos, size, layer: Layer::Ground, rot },
            RigidBody::on(d, LayerGroup::Lower),
            Dynamic { inertia: 1.0, velocity, friction: 0.0 },
        ))
        .id()
}

/// P10: facing follows the velocity, keeps its heading below min_turn_speed, and turns at most max_turn_rad_s x dt.
#[test]
fn p10_facing_follows_velocity_and_is_kept_below_min_speed() {
    // The default config: no turn limit.
    let mut a = app(false, WorldSize::V0, PhysicsConfig::default());
    let e = body(&mut a, Vec2::new(5.0, 5.0), 1.0, 0.0, Vec2::new(0.3, 0.4), 0.0);
    run(&mut a, 1);
    let rot = a.world().get::<Transform2>(e).unwrap().rot;
    let v = a.world().get::<Dynamic>(e).unwrap().velocity;
    assert!((rot - v.y.atan2(v.x)).abs() <= 1e-5, "P10: rot {rot} is not the heading of velocity {v:?}");

    // Below min_turn_speed (0.05 m/s): the facing stays.
    let mut a = app(false, WorldSize::V0, PhysicsConfig::default());
    let e = body(&mut a, Vec2::new(5.0, 5.0), 1.0, 0.0, Vec2::new(0.01, 0.0), 1.0);
    run(&mut a, 1);
    assert!((a.world().get::<Transform2>(e).unwrap().rot - 1.0).abs() <= 1e-6, "P10: a slow body keeps its facing");

    // Turn limit 3 rad/s at dt 1/30: a turn of pi/2 moves the facing by exactly 0.1.
    let cfg = PhysicsConfig { max_turn_rad_s: 3.0, ..PhysicsConfig::default() };
    let mut a = app(false, WorldSize::V0, cfg);
    let e = body(&mut a, Vec2::new(5.0, 5.0), 1.0, 0.0, Vec2::new(0.0, 0.5), 0.0);
    run(&mut a, 1);
    let rot = a.world().get::<Transform2>(e).unwrap().rot;
    assert!((rot - 0.1).abs() <= 1e-5, "P10: turn-limited facing {rot}, want 0.1");
}

/// P11: push-out at a level-0 wall points away from the wall.
#[test]
fn p11_push_out_at_a_level_0_wall_points_away() {
    let ws = WorldSize { w: 512, h: 512 };
    let mut a = app(true, ws, PhysicsConfig::default());
    // A ground rock 2 m (20 cells) wide, density 50, centred on cell (28, 28): zone D.
    spawn_rock(a.world_mut(), Vec2::new(2.8, 2.8), 20.0, CollisionMask::GROUND);
    // A body just right of it, at cell 43 (zone D, level 0).
    let e = body(&mut a, Vec2::new(4.3, 2.8), 1.0, 1.0, Vec2::ZERO, 0.0);
    run(&mut a, 1);
    let s = st(&a);
    let cell = a.world().get::<Transform2>(e).unwrap().pos * 10.0;
    let cell = IVec2::new(cell.x.floor() as i32, cell.y.floor() as i32);
    assert_eq!(s.hi_at(cell), Lod::L0, "P11: the body is in zone D");
    let (p, _) = a.world().resource::<PushOutMap>().layers[0].sample(&s, Lod::L0, cell).expect("in world");
    assert!(p[0] > 0.0, "P11: push x {} does not point away from the rock (east)", p[0]);
    assert!(p[1].abs() < p[0].abs(), "P11: push y {} is not smaller than x {}", p[1], p[0]);
}

/// P12: a moving body writes its own hi level as the mean of its cells, and every coarser level is the mean of its
/// children (the full chain). Density 4, edge share 1 (flat squares).
#[test]
fn p12_moving_density_is_the_mean_of_its_cells_down_the_chain() {
    let ws = WorldSize { w: 512, h: 512 };
    let cfg = PhysicsConfig { edge_share: 1.0, ..PhysicsConfig::default() };
    let mut a = app(true, ws, cfg);
    // Zone D: 8 x 8 cells on one level-0 texel (cells 48..56 x 48..56).
    body(&mut a, Vec2::new(5.2, 5.2), 8.0, 4.0, Vec2::ZERO, 0.0);
    run(&mut a, 1);
    let s = st(&a);
    let dm = a.world().resource::<DensityMap>();
    let v = dm.layers[0].get(&s, Lod::L0, IVec2::new(52, 52)).unwrap();
    assert!((v - 4.0).abs() <= 1e-5, "P12: 8x8 cells on one level-0 texel give {v}, want 4.0");

    // Zone D, 4 x 4 cells on the same texel: 1.0.
    let mut a = app(true, ws, PhysicsConfig { edge_share: 1.0, ..PhysicsConfig::default() });
    body(&mut a, Vec2::new(5.0, 5.0), 4.0, 4.0, Vec2::ZERO, 0.0);
    run(&mut a, 1);
    let s = st(&a);
    let v = a.world().resource::<DensityMap>().layers[0].get(&s, Lod::L0, IVec2::new(52, 52)).unwrap();
    assert!((v - 1.0).abs() <= 1e-5, "P12: 4x4 cells on one level-0 texel give {v}, want 1.0");

    // Zone B: 2 x 2 cells on one level-2 texel (cells 200..202 x 200..202). The full chain: L2 4, L1 1, L0 0.25.
    let mut a = app(true, ws, PhysicsConfig { edge_share: 1.0, ..PhysicsConfig::default() });
    body(&mut a, Vec2::new(20.1, 20.1), 2.0, 4.0, Vec2::ZERO, 0.0);
    run(&mut a, 1);
    let s = st(&a);
    let dm = a.world().resource::<DensityMap>();
    let c = IVec2::new(200, 200);
    assert_eq!(s.hi_at(c), Lod::L2, "P12: zone B");
    let l2 = dm.layers[0].get(&s, Lod::L2, c).unwrap();
    let l1 = dm.layers[0].get(&s, Lod::L1, c).unwrap();
    let l0 = dm.layers[0].get(&s, Lod::L0, c).unwrap();
    assert!((l2 - 4.0).abs() <= 1e-5, "P12: L2 {l2}, want 4.0");
    assert!((l1 - 1.0).abs() <= 1e-5, "P12: L1 {l1}, want 1.0");
    assert!((l0 - 0.25).abs() <= 1e-5, "P12: L0 {l0}, want 0.25");
    assert!(dm.layers[0].get(&s, Lod::L3, c).is_none(), "P12: level 3 has no value in zone B");
}

/// P13: statics reduce by Max and DensityMap = StaticBase + moving. A 1-cell rock of density 50 in zone D gives StaticBase
/// level 0 = 50 (Max, not a mean). The 4 x 4 body of P12 on the same texel adds 1.0: DensityMap = 51.
#[test]
fn p13_statics_reduce_by_max_and_add_to_moving() {
    let ws = WorldSize { w: 512, h: 512 };
    let cfg = PhysicsConfig { edge_share: 1.0, ..PhysicsConfig::default() };
    let mut a = app(true, ws, cfg);
    // A 1-cell rock at cell (48, 48), density 50, on the Ground layer.
    spawn_rock(a.world_mut(), Vec2::new(4.85, 4.85), 1.0, CollisionMask::GROUND);
    body(&mut a, Vec2::new(5.0, 5.0), 4.0, 4.0, Vec2::ZERO, 0.0);
    run(&mut a, 1);
    let s = st(&a);
    let c = IVec2::new(49, 49);
    let base = a.world().resource::<StaticBase>().density[CollisionLayer::Ground as usize].get(&s, Lod::L0, c).unwrap();
    assert!((base - 50.0).abs() <= 1e-4, "P13: static level 0 {base}, want 50 (Max)");
    let map = a.world().resource::<DensityMap>().layers[CollisionLayer::Ground as usize].get(&s, Lod::L0, c).unwrap();
    assert!((map - 51.0).abs() <= 1e-4, "P13: density map level 0 {map}, want 51");

    // Two overlapping rocks on one cell add up at cell resolution, as in v0: 100.
    let mut a = app(true, ws, cfg);
    for _ in 0..2 {
        spawn_rock(a.world_mut(), Vec2::new(4.85, 4.85), 1.0, CollisionMask::GROUND);
    }
    run(&mut a, 1);
    let s = st(&a);
    let base = a.world().resource::<StaticBase>().density[CollisionLayer::Ground as usize].get(&s, Lod::L0, c).unwrap();
    assert!((base - 100.0).abs() <= 1e-4, "P13: two overlapping rocks give {base}, want 100");
}

/// P14: at every texel of every level the push is the density gradient per cell (2.3), where a neighbour without the
/// level reads its finest one and a neighbour outside the world reads bank_density. Checked against the formula texel by
/// texel, with LOD off, on one screen that covers the map, and on zones inside a larger map (wrapped windows).
#[test]
fn p14_push_out_is_the_gradient_at_every_texel() {
    let cfg = PhysicsConfig::default();
    let screen = LodSettings { zoom_min: 8.0, zoom_max: 8.0, screen_px: [1024, 256].into(), ..LodSettings::default() };
    let zoomed = LodSettings { zoom_min: 4.0, zoom_max: 4.0, ..lod_settings(true) };
    for (name, settings, ws, centre, zoom) in [
        ("LOD off", LodSettings { enabled: false, ..LodSettings::default() }, WorldSize::V0, Vec2::new(12.8, 8.0), 8.0),
        ("whole map", screen.clone(), WorldSize::V0, Vec2::new(12.8, 8.0), 8.0),
        ("zones", lod_settings(true), WorldSize { w: 512, h: 512 }, Vec2::splat(CAMERA), 8.0),
        ("zoomed out", zoomed, WorldSize { w: 512, h: 512 }, Vec2::new(7.0, 13.0), 4.0),
    ] {
        let st = LodState::build(&settings, ws, &Viewport { centre, size_m: Vec2::ZERO, zoom });
        let mut density = DensityMap::new(&st);
        for (c, l) in density.layers.iter_mut().enumerate() {
            for k in Lod::ALL {
                // Fixed, uneven values.
                for (i, v) in l.level_mut(k).iter_mut().enumerate() {
                    *v = ((i * 7919 + c * 31 + k.0 as usize * 17) % 101) as f32;
                }
            }
        }
        let mut push = PushOutMap::new(&st);
        for k in Lod::ALL {
            push_out_level(&st, &cfg, &density, &mut push, k);
            let n = k.cells_per_texel() as i32;
            let r = st.window_rect(k);
            for c in 0..2 {
                let d = |x: i32, y: i32| {
                    let cell = IVec2::new(x * n + n / 2, y * n + n / 2);
                    density.layers[c].sample(&st, k, cell).map_or(cfg.bank_density, |(v, _)| v)
                };
                for y in r.y0 / n..r.y1 / n {
                    for x in r.x0 / n..r.x1 / n {
                        let Some(p) = push.layers[c].get(&st, k, IVec2::new(x * n, y * n)) else { continue };
                        let g = Vec2::new(d(x + 1, y) - d(x - 1, y), d(x, y + 1) - d(x, y - 1)) / (2.0 * n as f32);
                        let want = [-g.x, -g.y, g.length()];
                        assert!((0..3).all(|i| (p[i] - want[i]).abs() <= 1e-4), "P14 {name} {k:?} ({x}, {y}): {p:?}, want {want:?}");
                    }
                }
            }
        }
    }
}

/// P15: only the chunks near a body or a changed rock are redone, and the maps are still those of a full redo: after a
/// body jumped, one was removed and a rock went away, they equal the maps of a fresh app with the same things in it.
#[test]
fn p15_busy_chunks_give_the_maps_of_a_full_redo() {
    let ws = WorldSize { w: 512, h: 512 };
    let rock = |a: &mut App, at: f32| spawn_rock(a.world_mut(), Vec2::splat(at), 20.0, CollisionMask::GROUND);
    for lod in [true, false] {
        let mut a = app(lod, ws, PhysicsConfig::default());
        let jumper = body(&mut a, Vec2::new(30.4, 30.4), 6.0, 5.0, Vec2::ZERO, 0.0);
        let gone = body(&mut a, Vec2::new(40.0, 9.6), 9.0, 5.0, Vec2::ZERO, 0.0);
        rock(&mut a, 20.0);
        let melts = rock(&mut a, 10.8);
        run(&mut a, 1);
        a.world_mut().get_mut::<Transform2>(jumper).unwrap().pos = Vec2::new(12.75, 40.3);
        a.world_mut().get_mut::<Dynamic>(jumper).unwrap().velocity = Vec2::ZERO;
        a.world_mut().despawn(gone);
        run(&mut a, 1);
        let todo = a.world().resource::<physics::PhysicsMetrics>().busy_chunks;
        assert!(todo < 32 * 32 / 4, "P15 lod {lod}: {todo} chunks redone");
        a.world_mut().despawn(melts);
        run(&mut a, 1);

        let mut b = app(lod, ws, PhysicsConfig::default());
        body(&mut b, Vec2::new(12.75, 40.3), 6.0, 5.0, Vec2::ZERO, 0.0);
        rock(&mut b, 20.0);

        run(&mut b, 1);
        for k in Lod::ALL {
            for c in 0..2 {
                let d = |x: &App| x.world().resource::<DensityMap>().layers[c].level(k).to_vec();
                let p = |x: &App| x.world().resource::<PushOutMap>().layers[c].level(k).to_vec();
                assert!(d(&a).iter().zip(&d(&b)).all(|(x, y)| (x - y).abs() < 1e-4), "P15 lod {lod} {k:?}: density");
                let near = |x: &[f32; 3], y: &[f32; 3]| (0..3).all(|i| (x[i] - y[i]).abs() < 1e-4);
                assert!(p(&a).iter().zip(&p(&b)).all(|(x, y)| near(x, y)), "P15 lod {lod} {k:?}: push");
            }
        }
    }
}
