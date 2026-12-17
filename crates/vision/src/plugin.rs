use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Added, Commands, Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use serde::{Deserialize, Serialize};
use bevy_platform::time::Instant;
use ln_core::{in_slice, SimTick, Transform2, TickSet, VisionResult};
use maps::{footprint, ColorMap, MapsSet, WorldSize};

use crate::components::{NearSightedVision, VisionTargets};
use crate::scan::{scan, View};
use crate::VisionSet;

/// Scan cadence. Default 15 ticks (0.5 sim s): one fifteenth of the creatures scan each tick.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VisionConfig {
    /// Ticks between two scans of one creature. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub every: u32,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self { every: 15 }
    }
}

/// Counts and timing for hosts and examples. Nothing in the simulation reads it. Values are this tick's.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct VisionMetrics {
    pub scans: u32,
    pub texels: u64,
    pub scan_ms: f64,
}

/// Gives every creature that has just gained a NearSightedVision an empty VisionResult.
pub fn attach_system(mut commands: Commands, q: Query<Entity, (Added<NearSightedVision>, Without<VisionResult>)>) {
    for e in &q {
        commands.entity(e).insert(VisionResult::default());
    }
}

/// Scans the creatures whose slice is due this tick (in_slice on the entity index).
pub fn scan_system(
    cfg: Res<VisionConfig>,
    ws: Res<WorldSize>,
    map: Res<ColorMap>,
    tick: Res<SimTick>,
    mut m: ResMut<VisionMetrics>,
    mut q: Query<(Entity, &Transform2, &NearSightedVision, &VisionTargets, &mut VisionResult)>,
) {
    let t0 = Instant::now();
    let every = cfg.every.max(1);
    let now = tick.0;
    let ws = *ws;
    let map: &ColorMap = &map;
    let scans = AtomicU32::new(0);
    let texels = AtomicU64::new(0);
    q.par_iter_mut().for_each(|(e, t, vis, targets, mut res)| {
        if !in_slice(e.index_u32(), every, now) {
            return;
        }
        let v = View::new(t.pos, vis.range, footprint(t.pos, t.size, ws));
        scan(map, ws, &v, vis.groups, &targets.0, &mut res);
        res.tick = now;
        scans.fetch_add(1, Ordering::Relaxed);
        texels.fetch_add(res.scanned as u64, Ordering::Relaxed);
    });
    m.scans = scans.into_inner();
    m.texels = texels.into_inner();
    m.scan_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Needs CorePlugin and MapsPlugin added before this plugin (the colour map and WorldSize come from maps).
pub struct VisionPlugin;

impl Plugin for VisionPlugin {
    fn build(&self, app: &mut App) {
        assert!(
            app.world().contains_resource::<ColorMap>(),
            "VisionPlugin needs MapsPlugin added first (ColorMap)"
        );
        app.insert_resource(VisionConfig::default())
            .init_resource::<VisionMetrics>()
            .configure_sets(FixedUpdate, VisionSet::Scan.after(MapsSet::Color).in_set(TickSet::Behaviour))
            .add_systems(FixedUpdate, (attach_system, scan_system).chain().in_set(VisionSet::Scan));
    }
}
