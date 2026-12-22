//! F7–F9: routing by body size, the node values per level, and the nodes of a window that enters the view. F7 and F8 are
//! LOD on (512 x 512 map, zoom 8, camera at cell 256); F8 also has a LOD-off check. Each test runs at most 1 tick
//! after set-up. Densities are written straight into DensityMap (no physics).

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use lod::{LodSettings, LodState, Viewport};
use ln_core::{CorePlugin, IVec2, Layer, Lod, SimTick, Transform2, Vec2, WorldSize};
use maps::{CollisionLayer, DensityMap, MapsPlugin};
use pathfinding::{node_of, size_level, NavConfig, NavGrid, Path, PathRequest, PathStatus, PathfindingPlugin};

const TICK_NS: u64 = 33_333_334;
/// The camera centre (metres) of the 512 x 512 LOD map: cell 256.
const CAMERA: f32 = 25.65;

/// LOD settings for the 512 world: screen 240 x 135 px at zoom 8, chunk 16 cells (zone A 64, B 128, C 256 cells).
fn lod_settings(enabled: bool) -> LodSettings {
    LodSettings { enabled, zoom_min: 8.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() }
}

fn make_app(lod: bool, centre: f32, nav_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: WorldSize { w: 512, h: 512 },
            comfort_every: 1,
            comfort_offset: 0,
            lod: lod_settings(lod),
            ..MapsPlugin::default()
        })
        .add_plugins(PathfindingPlugin)
        .insert_resource(NavConfig { nav_every, ..NavConfig::default() })
        .insert_resource(Viewport { centre: Vec2::splat(centre), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

fn run_ticks(app: &mut App, n: u64) {
    let target = app.world().resource::<SimTick>().0 + n;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn walker(app: &mut App, pos: Vec2, size: f32, goal: Vec2) -> Entity {
    app.world_mut()
        .spawn((Transform2 { pos, size, layer: Layer::Ground, rot: 0.0 }, PathRequest { goal, layer: CollisionLayer::Ground }))
        .id()
}

fn path(app: &App, e: Entity) -> Path {
    app.world().get::<Path>(e).expect("walker has no Path").clone()
}

/// F7: the level by body size, pure, and then the routed level of each body in zone A.
#[test]
fn f7_nav_level_follows_body_size_and_the_ends_levels() {
    let cfg = NavConfig::default();
    assert_eq!(size_level(1.0, &cfg), Lod::L3);
    assert_eq!(size_level(3.0, &cfg), Lod::L2);
    assert_eq!(size_level(5.0, &cfg), Lod::L1);
    assert_eq!(size_level(10.0, &cfg), Lod::L0);

    // Both ends in zone A (cells 230 and 280): a size-1 body routes on L3, a size-10 body on L0.
    let mut app= make_app(true, CAMERA, 1);
    let small = walker(&mut app, Vec2::new(23.0, 23.0), 1.0, Vec2::new(28.0, 28.0));
    let big = walker(&mut app, Vec2::new(23.0, 23.0), 10.0, Vec2::new(28.0, 28.0));
    run_ticks(&mut app, 1);
    let st = app.world().resource::<LodState>().clone();
    let nav = app.world().resource::<NavGrid>();
    for (e, want) in [(small, Lod::L3), (big, Lod::L0)] {
        let p = path(&app, e);
        assert_eq!(p.status, PathStatus::Ready);
        assert_eq!(p.lod, want, "F7: routed level");
        let level = &nav.layers[0][want.0 as usize];
        for n in &p.nodes {
            assert!(!level.blocked(&st, node_of(*n, want)), "F7: node {n:?} is blocked at {want:?}");
        }
    }

    // A size-1 body in zone A with its goal in zone D, nothing in the way: the route is on L0, and its first leg is
    // solved again on L3 up to the edge of window 3.
    let mut app = make_app(true, CAMERA, 1);
    app.world_mut().resource_mut::<NavConfig>().check_every = 1;
    let goal = Vec2::new(5.0, 5.0);
    let e = walker(&mut app, Vec2::new(23.0, 23.0), 1.0, goal);
    run_ticks(&mut app, 1);
    let st = app.world().resource::<LodState>().clone();
    let p = path(&app, e);
    assert_eq!(p.status, PathStatus::Ready);
    assert_eq!(p.lod, Lod::L3, "F7: the first leg is on L3");
    assert!(p.partial, "F7: a refined path is partial");
    assert_eq!(app.world().resource::<pathfinding::PathMetrics>().refined, 1, "F7: one refined leg");
    let w3 = st.window_rect(Lod::L3);
    let first = node_of(p.nodes[0], Lod::L3);
    assert!(w3.contains(first.x, first.y), "F7: the leg ends inside window 3, got cell {first:?}");
    assert_eq!(p.nodes.last(), Some(&goal), "F7: the coarse route follows the leg");

    // Heading for a node outside window 3 is not a blocked path.
    app.world_mut().get_mut::<Path>(e).unwrap().cursor = 1;
    run_ticks(&mut app, 1);
    assert_eq!(path(&app, e).status, PathStatus::Ready, "F7: a node outside the fine window is not a wall");
}

/// F8: a node reads the density at its own level. LOD on: a level-1 node over a static density 30 is cost 31 and a wall;
/// a level-0 node in zone D over a texel holding 3 is cost 4 and not a wall. LOD off: a level-1 node is the mean and max
/// of its 16 level-3 cells.
#[test]
fn f8_a_node_reads_the_density_at_its_own_level() {
    let mut app= make_app(true, CAMERA, 1);
    // Zone A level-1 node (57, 57) = cells 228..232.
    let a_node = IVec2::new(57, 57);
    // Zone D level-0 node (5, 5) = cells 40..48.
    let d_node = IVec2::new(5, 5);
    {
        let mut dens = app.world_mut().resource_mut::<DensityMap>();
        *dens.layers[0].texel_mut(Lod::L1, a_node) = 30.0;
        *dens.layers[0].texel_mut(Lod::L0, d_node) = 3.0;
    }
    run_ticks(&mut app, 1);
    let nav = app.world().resource::<NavGrid>();
    let st = app.world().resource::<LodState>().clone();
    let a = &nav.layers[0][1];
    assert!((a.cost_at(a_node) - 31.0).abs() <= 1e-5, "F8: level-1 cost {}", a.cost_at(a_node));
    assert!(a.blocked(&st, a_node), "F8: level-1 node over density 30 is a wall");
    let d = &nav.layers[0][0];
    assert!((d.cost_at(d_node) - 4.0).abs() <= 1e-5, "F8: level-0 cost {}", d.cost_at(d_node));
    assert!(!d.blocked(&st, d_node), "F8: level-0 node over density 3 is not a wall");

    // LOD off: level-1 node (50, 50) = cells 200..204 x 200..204. One cell at 25: mean 25/16, max 25 (a wall).
    let mut off = make_app(false, 0.0, 1);

    {
        let mut dens = off.world_mut().resource_mut::<DensityMap>();
        *dens.layers[0].texel_mut(Lod::L3, IVec2::new(201, 201)) = 25.0;
    }
    run_ticks(&mut off, 1);
    let nav = off.world().resource::<NavGrid>();
    let st = off.world().resource::<LodState>().clone();
    let l1 = &nav.layers[0][1];
    let node = IVec2::new(50, 50);
    assert!((l1.cost_at(node) - (1.0 + 25.0 / 16.0)).abs() <= 1e-5, "F8: LOD-off level-1 cost {}", l1.cost_at(node));
    assert!(l1.blocked(&st, node), "F8: LOD-off level-1 node with a 25 cell is a wall");
}

/// F9: nodes of a window that enters the view are rebuilt in the same tick, even when nav_every would not reach them.
/// A rock density in the level-1 texel just outside window 1 (cells 120..124; window 1 starts at 128). The camera moves
/// left, window 1 takes cells 120..124 in, and with nav_every 1000 the node is still a wall after one tick.
#[test]
fn f9_nodes_entering_a_window_are_rebuilt_in_the_same_tick() {
    let mut app= make_app(true, CAMERA, 1000);
    // Run once so the grid is built for the first window.
    run_ticks(&mut app, 1);
    let node = IVec2::new(30, 30); // level-1 texel of cells 120..124 x 120..124
    {
        let mut dens = app.world_mut().resource_mut::<DensityMap>();
        *dens.layers[0].texel_mut(Lod::L1, node) = 30.0;
    }
    let before = app.world().resource::<LodState>().clone();
    assert!(!before.window_rect(Lod::L1).contains(120, 120), "F9: cell 120 starts outside window 1");
    app.insert_resource(Viewport { centre: Vec2::splat(15.0), size_m: Vec2::ZERO, zoom: 8.0 });
    run_ticks(&mut app, 1);
    let st = app.world().resource::<LodState>().clone();
    assert!(st.window_rect(Lod::L1).contains(120, 120), "F9: window 1 now holds cell 120");
    let nav = app.world().resource::<NavGrid>();
    assert!(nav.layers[0][1].blocked(&st, node), "F9: the entering node is a wall after one tick");
}

/// F9: before the first tick a level has no nodes, and reading one gives a wall instead of a panic.
#[test]
fn f9_unallocated_level_is_blocked() {
    let app = make_app(true, CAMERA, 1);
    let st = app.world().resource::<LodState>();
    for lod in Lod::ALL {
        assert!(pathfinding::NavLevel::new(lod).blocked(st, node_of(Vec2::splat(CAMERA), lod)), "F9: {lod:?} has no nodes yet");
    }
}
