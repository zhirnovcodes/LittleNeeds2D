//! Creature comfort is read at level 1 or coarser (maturity-comfort spec, section C): MC-10. One frame.

use std::time::Duration;

use bevy_app::App;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ln_core::{CorePlugin, Layer, SimTick, Transform2, Vec2};
use lod::{LodSettings, Viewport};
use maps::{MapsPlugin, WorldSize};
use stats::{Stats, StatsConfig, StatsPlugin, StatsMetrics};

const TICK_NS: u64 = 33_333_334;
const WS: WorldSize = WorldSize { w: 512, h: 512 };
const CAMERA: f32 = 25.65;

/// MC-10: a creature in zone A (the viewport) reads its comfort at level 1, the finest comfort has: no cell is read at
/// level 2 or 3, and the level-1 count is positive. One frame, with the comfort cadence at every tick.
#[test]
fn mc10_stats_read_comfort_at_level_1_or_coarser() {
    let settings = LodSettings { zoom_min: 2.0, zoom_max: 8.0, screen_px: (240, 135).into(), chunk: 16, ..LodSettings::default() };
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed: 3 })
        .add_plugins(MapsPlugin { size: WS, comfort_every: 1, comfort_offset: 0, lod: settings, ..MapsPlugin::default() })
        .add_plugins(StatsPlugin)
        .insert_resource(StatsConfig { comfort: 1, ..StatsConfig::default() })
        .insert_resource(Viewport { centre: Vec2::splat(CAMERA), size_m: Vec2::ZERO, zoom: 8.0 })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_nanos(TICK_NS)));
    app.world_mut().spawn((Transform2 { pos: Vec2::splat(CAMERA), size: 3.0, layer: Layer::Ground, rot: 0.0 }, Stats([50.0; 7])));

    let target = app.world().resource::<SimTick>().0 + 1;
    while app.world().resource::<SimTick>().0 < target {
        app.update();
    }
    let reads = app.world().resource::<StatsMetrics>().comfort_reads_per_level;
    assert_eq!(reads[2], 0, "no comfort read at level 2");
    assert_eq!(reads[3], 0, "no comfort read at level 3");
    assert!(reads[1] > 0, "the comfort was read at level 1: {reads:?}");
}
