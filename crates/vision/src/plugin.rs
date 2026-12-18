use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Added, Commands, Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_platform::time::Instant;
use lod::LodState;
use ln_core::{in_slice, LongVisionResult, Render, SimTick, TickSet, Transform2, VisionResult};
use maps::{footprint, ColorMap, MapsSet, WorldSize};
use serde::{Deserialize, Serialize};

use crate::components::{LongRangeVision, NearSightedVision, VisionTargets};
use crate::scan::{long_scan, scan, View};
use crate::VisionSet;

/// Scan cadences. Defaults: near every 15 ticks (0.5 sim s), long-range every 30. Both are set by the sim from update_times.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VisionConfig {
    /// Ticks between two near scans of one creature. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub every: u32,
    /// Ticks between two long-range scans of one creature. Cadence: set by the sim from update_times.
    #[serde(skip)]
    pub long_every: u32,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self { every: 15, long_every: 30 }
    }
}

/// Counts and timing for hosts and examples. Nothing in the simulation reads it. Values are this tick's.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct VisionMetrics {
    pub scans: u32,
    pub texels: u64,
    pub scan_ms: f64,
    /// Near-scan texels examined per level (index = level 0..=3).
    pub texels_per_level: [u64; 4],
    /// Long-range scans this tick.
    pub long_scans: u32,
    /// Long-range texels examined (coarse and refine), this tick.
    pub long_texels: u64,
    /// Wall time of this tick's long-range scans.
    pub long_ms: f64,
}

/// Gives every creature that has just gained a NearSightedVision an empty VisionResult, and every one that has gained a
/// LongRangeVision an empty LongVisionResult.
pub fn attach_system(
    mut commands: Commands,
    near: Query<Entity, (Added<NearSightedVision>, Without<VisionResult>)>,
    long: Query<Entity, (Added<LongRangeVision>, Without<LongVisionResult>)>,
) {
    for e in &near {
        commands.entity(e).insert(VisionResult::default());
    }
    for e in &long {
        commands.entity(e).insert(LongVisionResult::default());
    }
}

/// The colour a creature writes its footprint with: its group and render bucket.
fn own_view(t: &Transform2, render: Option<&Render>, ws: WorldSize, pos_range: u16) -> View {
    let v = View::new(t.pos, pos_range, footprint(t.pos, t.size, ws));
    match render {
        Some(r) => v.with_colour(t.layer.group(), r.bucket()),
        None => v,
    }
}

/// Scans the creatures whose slice is due this tick (in_slice on the entity index).
pub fn scan_system(
    cfg: Res<VisionConfig>,
    ws: Res<WorldSize>,
    st: Res<LodState>,
    map: Res<ColorMap>,
    tick: Res<SimTick>,
    mut m: ResMut<VisionMetrics>,
    mut q: Query<(Entity, &Transform2, &NearSightedVision, &VisionTargets, Option<&Render>, &mut VisionResult)>,
) {
    let t0 = Instant::now();
    let every = cfg.every.max(1);
    let now = tick.0;
    let ws = *ws;
    let st: &LodState = &st;
    let map: &ColorMap = &map;
    let scans = AtomicU32::new(0);
    let texels = AtomicU64::new(0);
    let mut per_level = [0u64; 4];
    let per = std::sync::Mutex::new([0u64; 4]);
    q.par_iter_mut().for_each(|(e, t, vis, targets, render, mut res)| {
        if !in_slice(e.index_u32(), every, now) {
            return;
        }
        let v = own_view(t, render, ws, vis.range);
        let pl = scan(map, st, ws, &v, vis.groups, &targets.0, &mut res);
        res.tick = now;
        scans.fetch_add(1, Ordering::Relaxed);
        texels.fetch_add(res.scanned as u64, Ordering::Relaxed);
        let mut acc = per.lock().unwrap();
        for k in 0..4 {
            acc[k] += pl[k];
        }
    });
    per_level.copy_from_slice(&per.into_inner().unwrap());
    m.scans = scans.into_inner();
    m.texels = texels.into_inner();
    m.texels_per_level = per_level;
    m.scan_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Long-range scans, after the near scan, on their own slice (long_every). Writes only LongVisionResult.
pub fn long_range_scan_system(
    cfg: Res<VisionConfig>,
    ws: Res<WorldSize>,
    st: Res<LodState>,
    map: Res<ColorMap>,
    tick: Res<SimTick>,
    mut m: ResMut<VisionMetrics>,
    mut q: Query<(Entity, &Transform2, &LongRangeVision, &VisionTargets, Option<&Render>, &mut LongVisionResult)>,
) {
    let t0 = Instant::now();
    let every = cfg.long_every.max(1);
    let now = tick.0;
    let ws = *ws;
    let st: &LodState = &st;
    let map: &ColorMap = &map;
    let scans = AtomicU32::new(0);
    let texels = AtomicU64::new(0);
    q.par_iter_mut().for_each(|(e, t, vis, targets, render, mut res)| {
        if !in_slice(e.index_u32(), every, now) {
            return;
        }
        let v = own_view(t, render, ws, vis.range);
        let n = long_scan(map, st, ws, &v, vis.groups, &targets.0, vis.refine_k as usize, &mut res);
        res.tick = now;
        scans.fetch_add(1, Ordering::Relaxed);
        texels.fetch_add(n as u64, Ordering::Relaxed);
    });
    m.long_scans = scans.into_inner();
    m.long_texels = texels.into_inner();
    m.long_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Needs CorePlugin and MapsPlugin added before this plugin (the colour map, LodState and WorldSize come from maps).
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
            .add_systems(
                FixedUpdate,
                (attach_system, scan_system, long_range_scan_system).chain().in_set(VisionSet::Scan),
            );
    }
}
