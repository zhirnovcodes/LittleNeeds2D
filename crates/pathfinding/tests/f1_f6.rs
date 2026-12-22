//! F1-F6 and F10. Tests write density straight into DensityMap (no physics). Except F5, nav_every is 1
//! so the grid is current after one tick.

use std::time::Duration;

use bevy_app::App;
use bevy_ecs::entity::Entity;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{CorePlugin, IVec2, Layer, SimTick, Transform2, Vec2};
use maps::{CollisionLayer, DensityMap, MapsPlugin, WorldSize};
use lod::LodState;
use ln_core::Lod;
use pathfinding::{line_clear, node_of, NavConfig, NavGrid, NavLevel, Path, PathMetrics, PathRequest, PathStatus, PathfindingPlugin};

/// One tick per app.update(): 33,333,334 ns is just over 1/30 s.
const TICK_NS: u64 = 33_333_334;
/// Test body speed, metres per tick.
const WALK_STEP: f32 = 0.1;

fn app(nav_every: u32) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 1 })
        .add_plugins(MapsPlugin {
            size: WorldSize::V0,
            comfort_every: 15,
            comfort_offset: 0, ..MapsPlugin::default() })
        .add_plugins(PathfindingPlugin)
        .insert_resource(NavConfig {
            nav_every,
            ..NavConfig::default()
        })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    // Startup allocates the maps textures (LodState, LodTex). Run it now so tests can write density before the first tick.
    app.world_mut().run_schedule(bevy_app::Startup);
    app
}

/// Runs until `n` more ticks have completed.
fn run_ticks(app: &mut App, n: u64) {
    let target = app.world().resource::<SimTick>().0 + n;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
}

fn body(app: &mut App, pos: Vec2) -> Entity {
    app.world_mut()
        .spawn(Transform2 {
            pos,
            size: 4.0,
            layer: Layer::Ground,
            rot: 0.0,
        })
        .id()
}

fn request(app: &mut App, e: Entity, goal: Vec2) {
    app.world_mut().entity_mut(e).insert(PathRequest {
        goal,
        layer: CollisionLayer::Ground,
    });
}

fn path(app: &App, e: Entity) -> Path {
    app.world().get::<Path>(e).expect("body has no Path").clone()
}

fn metrics(app: &App) -> PathMetrics {
    app.world().resource::<PathMetrics>().clone()
}

/// Writes `v` into the Ground density over level-3 texels [x0, x1) x [y0, y1), then builds the coarser levels from
/// level 3 with the mean, as physics does.
fn fill_ground(app: &mut App, x0: u32, y0: u32, x1: u32, y1: u32, v: f32) {
    let st = app.world().resource::<LodState>().clone();
    let mut dens = app.world_mut().resource_mut::<DensityMap>();
    for y in y0..y1 {
        for x in x0..x1 {
            *dens.layers[0].texel_mut(ln_core::Lod::L3, ln_core::IVec2::new(x as i32, y as i32)) = v;
        }
    }
    dens.layers[0].downsample(&st, lod::Reduce::Mean);
}

fn ground_nav(app: &App) -> &NavLevel {
    &app.world().resource::<NavGrid>().layers[0][1]
}

/// Every consecutive segment, starting at `start`, passes the clear-line test.
fn assert_segments_clear(nav: &NavLevel, st: &LodState, start: Vec2, nodes: &[Vec2], cost_limit: f32) {
    let mut prev = node_of(start, Lod::L1);
    for n in nodes {
        let cur = node_of(*n, Lod::L1);
        assert!(line_clear(nav, st, prev, cur, cost_limit), "segment to {n:?} is not clear");
        prev = cur;
    }
}

/// Walks the body toward its current node until the path is Arrived. Returns true if it arrived.
fn walk(app: &mut App, e: Entity, max_ticks: u32) -> bool {
    for _ in 0..max_ticks {
        let p = path(app, e);
        if p.status == PathStatus::Arrived {
            return true;
        }
        if let Some(target) = p.current() {
            let mut t = app.world_mut().get_mut::<Transform2>(e).expect("body lost its Transform2");
            let d = target - t.pos;
            let dist = d.length();
            if dist > 0.0 {
                t.pos += d / dist * dist.min(WALK_STEP);
            }
        }
        run_ticks(app, 1);
    }
    path(app, e).status == PathStatus::Arrived
}

/// F1: a clear line is a single node.
#[test]
fn f1_clear_line_is_single_node() {
    let mut app = app(1);
    let goal = Vec2::new(12.0, 8.0);
    let e = body(&mut app, Vec2::new(2.0, 8.0));
    request(&mut app, e, goal);
    run_ticks(&mut app, 1);

    let p = path(&app, e);
    assert_eq!(p.status, PathStatus::Ready);
    assert_eq!(p.nodes.len(), 1);
    assert_eq!(p.nodes[0], goal);
    assert_eq!(metrics(&app).fast_paths, 1);
}

/// The F2 set-up: a wall with a gap, and a body at (3, 3) asking for (22, 3).
fn f2_wall_app() -> (App, Entity, Vec2, Vec2) {
    let mut app = app(1);
    // Wall: texels x 120..124 (node column 30), rows 0..152 (nodes 0..37). Gap at nodes 38, 39.
    fill_ground(&mut app, 120, 0, 124, 152, 50.0);
    let start = Vec2::new(3.0, 3.0);
    let goal = Vec2::new(22.0, 3.0);
    let e = body(&mut app, start);
    request(&mut app, e, goal);
    (app, e, start, goal)
}

/// F2: around a wall, every node free and every segment clear.
#[test]
fn f2_around_wall_every_node_free() {
    let (mut app, e, start, _goal) = f2_wall_app();
    run_ticks(&mut app, 1);

    let p = path(&app, e);
    assert_eq!(p.status, PathStatus::Ready);
    assert!(p.nodes.len() > 1, "expected a detour, got {} node(s)", p.nodes.len());

    let st = app.world().resource::<LodState>().clone();
    let nav = ground_nav(&app);
    for n in &p.nodes {
        let c = node_of(*n, Lod::L1);
        assert!(!nav.blocked(&st, c), "node {n:?} is a wall");
    }
    let st = app.world().resource::<LodState>().clone();
    assert_segments_clear(nav, &st, start, &p.nodes, 2.0);
}

/// F2 behaviour (not run by default, too many frames): the body walks the detour and reaches the goal.
/// About 200 ticks at 0.1 m a tick. Run with `cargo test --release --test f1_f6 -- --ignored`.
#[test]
#[ignore = "behaviour test: walks ~200 ticks; run with --ignored"]
fn f2_body_walks_detour_to_goal() {
    let (mut app, e, _start, goal) = f2_wall_app();
    assert!(walk(&mut app, e, 5000), "test body did not reach the goal");
    let body_pos = app.world().get::<Transform2>(e).unwrap().pos;
    assert!(body_pos.distance(goal) < 0.2, "body stopped at {body_pos:?}, goal {goal:?}");
}

/// F3: a walled-in goal fails, and the search stays within the level's node count.
#[test]
fn f3_unreachable_fails_without_hanging() {
    let mut app = app(1);
    // Goal at (12, 8) = node (30, 20). Ring of walls on nodes 28..=32 x 18..=22, interior 29..=31 x 19..=21 free.
    fill_ground(&mut app, 112, 72, 132, 92, 50.0);
    fill_ground(&mut app, 116, 76, 128, 88, 0.0);
    let e = body(&mut app, Vec2::new(2.0, 8.0));
    request(&mut app, e, Vec2::new(12.0, 8.0));
    run_ticks(&mut app, 1);

    assert_eq!(path(&app, e).status, PathStatus::Failed);
    let m = metrics(&app);
    assert_eq!(m.failed, 1);
    // The search runs on level 1; it can expand each node of that level's window (clipped to the world) at most once.
    let w = ground_nav(&app).window(app.world().resource::<LodState>());
    let limit = ((w.x1 - w.x0) * (w.y1 - w.y0)) as u32;
    assert!(m.max_expanded <= limit, "expanded {} nodes, limit {limit}", m.max_expanded);
}

/// F4: the budget caps solves per tick; requests are answered in the order they were asked.
#[test]
fn f4_budget_is_respected_in_order() {
    let mut app = app(1);
    let mut bodies = Vec::new();
    // 150 requests, budget 50 a tick: three ticks answer them all, in the order asked.
    for i in 0..150u32 {
        let start = Vec2::new(1.0 + (i % 10) as f32 * 0.5, 0.5 + (i / 10) as f32 * 0.7);
        let e = body(&mut app, start);
        request(&mut app, e, Vec2::new(20.0, 0.5 + (i % 20) as f32 * 0.7));
        bodies.push(e);
    }

    run_ticks(&mut app, 1);
    let ready: Vec<bool> = bodies
        .iter()
        .map(|&e| path(&app, e).status == PathStatus::Ready)
        .collect();
    assert_eq!(ready.iter().filter(|&&r| r).count(), 50, "tick 1 must solve exactly the budget");
    assert!(ready[..50].iter().all(|&r| r), "the first 50 asked must be the ones solved");
    assert!(ready[50..].iter().all(|&r| !r), "later requests must wait");
    assert_eq!(metrics(&app).solved_this_tick, 50);

    run_ticks(&mut app, 2);
    for &e in &bodies {
        assert_eq!(path(&app, e).status, PathStatus::Ready);
    }
}

/// F5: a path whose corridor gets a wall is requested again and avoids the wall.
#[test]
fn f5_blocked_route_is_requested_again() {
    // The grid refresh and the route check every tick, so the re-request comes within 3 ticks.
    let mut app = app(1);
    app.world_mut().resource_mut::<NavConfig>().check_every = 1;
    let goal = Vec2::new(22.0, 8.0);
    let e = body(&mut app, Vec2::new(2.0, 8.0));
    request(&mut app, e, goal);
    run_ticks(&mut app, 1);
    let first = path(&app, e);
    assert_eq!(first.status, PathStatus::Ready);
    assert_eq!(first.nodes.len(), 1);

    // Wall across the corridor: node column 25 (texels 100..104), rows 15..=24 (y 6 m to 10 m).
    fill_ground(&mut app, 100, 60, 104, 100, 50.0);

    let astar_before = metrics(&app).astar;
    let mut ticks = 0;
    while metrics(&app).astar == astar_before && ticks < 3 {
        run_ticks(&mut app, 1);
        ticks += 1;
    }
    assert!(metrics(&app).astar > astar_before, "blocked path was not re-requested within 3 ticks");

    let p = path(&app, e);
    assert_eq!(p.status, PathStatus::Ready);
    assert!(p.nodes.len() > 1, "new route should detour");
    let st = app.world().resource::<LodState>().clone();
    let nav = ground_nav(&app);
    for n in &p.nodes {
        let c = node_of(*n, Lod::L1);
        assert!(!nav.blocked(&st, c), "new route uses wall node {c:?}");
        assert!(!(c.x == 25 && (15..=24).contains(&c.y)), "new route crosses the wall at {c:?}");
    }
    let st = app.world().resource::<LodState>().clone();
    assert_segments_clear(nav, &st, Vec2::new(2.0, 8.0), &p.nodes, 2.0);
}

/// F6: a crowd band (density 5) is avoided when a detour is free, and crossed when the detour is walled off.
#[test]
fn f6_crowds_cost_not_walls() {
    // Band: nodes columns 22..=37 (x 8.8 m to 15.2 m), rows 0..=34 (y 0 to 14 m). Density 5: cost 6, not a wall.
    // Free detour below it, through rows 35..=39.
    let in_band = |c: IVec2| (22..38).contains(&c.x) && (0..35).contains(&c.y);
    let start = Vec2::new(3.0, 8.0);
    let goal = Vec2::new(23.0, 8.0);

    // Case A: detour free.
    {
        let mut app = app(1);
        fill_ground(&mut app, 88, 0, 152, 140, 5.0);
        let e = body(&mut app, start);
        request(&mut app, e, goal);
        run_ticks(&mut app, 1);
        let p = path(&app, e);
        assert_eq!(p.status, PathStatus::Ready, "crowd band must never fail a path");
        for n in &p.nodes {
            assert!(!in_band(node_of(*n, Lod::L1)), "detour case: path enters the band at {n:?}");
        }
    }

    // Case B: detour walled off by a rock across rows 35..=39.
    {
        let mut app = app(1);
        fill_ground(&mut app, 88, 0, 152, 140, 5.0);
        fill_ground(&mut app, 88, 140, 152, 160, 50.0);
        let e = body(&mut app, start);
        request(&mut app, e, goal);
        run_ticks(&mut app, 1);
        let p = path(&app, e);
        assert_eq!(p.status, PathStatus::Ready, "crowd band must never fail a path");
        assert!(
            p.nodes.iter().any(|n| in_band(node_of(*n, Lod::L1))),
            "walled-off case: path should cross the band"
        );
    }
}

/// F10: with a writer that reports its changes (DensityMap.version > 0), only the reported chunks are refreshed. A wall
/// written into chunk 0 and chunk 1, with only chunk 0 reported, shows in chunk 0 alone; reporting chunk 1 next tick
/// shows it there too. nav_every 1.
#[test]
fn f10_only_reported_chunks_are_refreshed() {
    let mut a = app(1);
    run_ticks(&mut a, 1);
    let (n0, n1) = (node_of(Vec2::new(1.0, 1.0), Lod::L1), node_of(Vec2::new(7.4, 1.0), Lod::L1));
    fill_ground(&mut a, 8, 8, 12, 12, 30.0);
    fill_ground(&mut a, 72, 8, 76, 12, 30.0);
    let chunk = |x0: i32| ln_core::TexRect { x0, y0: 0, x1: x0 + 64, y1: 64 };
    {
        let mut d = a.world_mut().resource_mut::<DensityMap>();
        d.version = 1;
        d.changed = vec![chunk(0)];
    }
    run_ticks(&mut a, 1);
    let st = a.world().resource::<LodState>().clone();
    assert!(ground_nav(&a).blocked(&st, n0), "reported chunk 0 is refreshed");
    assert!(!ground_nav(&a).blocked(&st, n1), "unreported chunk 1 keeps its old nodes");
    {
        let mut d = a.world_mut().resource_mut::<DensityMap>();
        d.version = 2;
        d.changed = vec![chunk(64)];
    }
    run_ticks(&mut a, 1);
    assert!(ground_nav(&a).blocked(&st, n1), "chunk 1 is refreshed once reported");
}
