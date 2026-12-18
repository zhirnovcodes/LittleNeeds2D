//! Density (2.1): the moving bodies' part (MovingDensity), the statics rasterised per job (Max), and the sum that
//! DensityMap holds at every level.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use bevy_platform::time::Instant;
use bevy_tasks::{ComputeTaskPool, ParallelSliceMut, TaskPool};
use ln_core::{IVec2, Lod, TexRect, Transform2, Vec2, WorldSize};
use lod::{LodState, LodTex, Reduce};
use maps::raster::{raster_chunk, ChunkCells, CHUNK_CELLS};
use maps::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use maps::{blob_depth, BlobShape, DensityMap, MapStatic, RasterJobs, StaticBase, StaticEntry, StaticIndex};

use crate::components::{Dynamic, RigidBody};
use crate::config::PhysicsConfig;
use crate::plugin::PhysicsMetrics;
use crate::push_out::Coverage;

/// The moving part of the density, per level, cleared every tick. DensityMap = StaticBase.density + this.
#[derive(Resource)]
pub struct MovingDensity {
    pub layers: [LodTex<f32>; 2],
}

impl MovingDensity {
    pub fn new(st: &LodState) -> Self {
        Self { layers: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)] }
    }

    /// Bytes per level, both layers.
    pub fn bytes(&self) -> [usize; 4] {
        let a = self.layers[0].bytes();
        let b = self.layers[1].bytes();
        [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
    }
}

/// Bin payload: density, layer mask, position (m), size (cells).
type Payload = (f32, maps::CollisionMask, Vec2, f32);

/// Every tick: textures follow the LOD state (the sizes change only with the settings or the world).
pub fn physics_ensure_system(st: Res<LodState>, mut moving: ResMut<MovingDensity>, mut m: ResMut<PhysicsMetrics>) {
    for l in moving.layers.iter_mut() {
        if Lod::ALL.iter().any(|&k| l.side(k) != st.texels(k)) {
            *l = LodTex::new(&st, 0.0);
        }
    }
    m.bytes_moving = moving.bytes();
}

/// Adds one body at every level that has texels in its footprint: each texel of level k whose first cell has hi k gets
/// density x deposit, where the deposit uses the body's square in that level's texels (2.1). Writes through the tile
/// phases (w.check is in cells).
fn add_moving(layers: &mut [LodTex<f32>; 2], st: &LodState, ws: WorldSize, it: &BinItem<Payload>, w: TileWriter, edge: f32) {
    let (density, mask, pos, size) = it.p;
    for k in Lod::ALL {
        if !st.levels[k.0 as usize].active {
            continue;
        }
        let cov = Coverage::new(pos, size, k, ws);
        for (x, y) in cov.rect.cells() {
            let t = IVec2::new(x, y);
            let r = k.texel_rect(t);
            let cell = IVec2::new(r.x0, r.y0);
            if st.hi_at(cell) != k {
                continue;
            }
            w.check(cell.x, cell.y);
            let v = density * cov.deposit(x, y, edge);
            for cl in mask.layers() {
                *layers[cl as usize].texel_mut(k, t) += v;
            }
        }
    }
}

/// Every tick: clears the moving part, adds every moving body through the tile phases, then downsamples (Mean) down to
/// level 0.
pub fn density_fill_system(
    cfg: Res<PhysicsConfig>,
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    mut moving: ResMut<MovingDensity>,
    mut bins: Local<TileBins<Payload>>,
    mut m: ResMut<PhysicsMetrics>,
    q: Query<(Entity, &Transform2, &RigidBody), (With<Dynamic>, Without<MapStatic>)>,
) {
    let t0 = Instant::now();
    for l in moving.layers.iter_mut() {
        for k in Lod::ALL {
            l.clear_level(k);
        }
    }
    bins.rebuild(*ws, 1, q.iter().map(|(e, t, rb)| (e, t.layer, t.pos, t.size, (rb.density, rb.layers, t.pos, t.size))));
    m.bodies = bins.len() as u32;
    m.oversize = bins.oversize.len() as u32;
    let edge = cfg.edge_share;
    let world = *ws;
    run_fill(world, &bins, *mode, |it, w| add_moving(&mut moving.layers, &st, world, it, w, edge));
    for l in moving.layers.iter_mut() {
        l.downsample(&st, Reduce::Mean);
    }
    m.density_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// One static's deposit at a cell, at cell resolution (v0's static_deposit, with the blob outline when there is one).
fn static_deposit(cov: &Coverage, shape: Option<BlobShape>, e: &StaticEntry, x: i32, y: i32, edge_share: f32) -> f32 {
    match shape {
        None => cov.deposit(x, y, edge_share),
        Some(s) => match blob_depth(Some(s), e.pos, e.size, x, y) {
            None => 0.0,
            Some(d) => 1.0 - (1.0 - edge_share.clamp(0.0, 1.0)) * d.min(1.0),
        },
    }
}

/// The chunks of every active window, as (level, chunk rect in cells).
fn chunk_rects(st: &LodState) -> Vec<(Lod, TexRect)> {
    let mut out = Vec::new();
    for k in Lod::ALL {
        if !st.levels[k.0 as usize].active {
            continue;
        }
        let r = st.window_rect(k);
        let mut cy = r.y0;
        while cy < r.y1 {
            let mut cx = r.x0;
            while cx < r.x1 {
                out.push((k, TexRect { x0: cx, y0: cy, x1: cx + CHUNK_CELLS, y1: cy + CHUNK_CELLS }));
                cx += CHUNK_CELLS;
            }
            cy += CHUNK_CELLS;
        }
    }
    out
}

/// Every tick: redoes the static density on the RasterJobs maps filled this tick. The edge share changes the rock
/// shape, so a change of PhysicsConfig.edge_share redoes every active chunk.
pub fn density_raster_system(
    cfg: Res<PhysicsConfig>,
    st: Res<LodState>,
    ws: Res<WorldSize>,
    jobs: Res<RasterJobs>,
    index: Res<StaticIndex>,
    mut base: ResMut<StaticBase>,
    mut m: ResMut<PhysicsMetrics>,
    statics: Query<(&RigidBody, Option<&BlobShape>)>,
    mut last_edge: Local<Option<f32>>,
    mut sc: Local<(Vec<[f32; 2]>, Vec<u32>)>,
) {
    let edge = cfg.edge_share;
    let all = *last_edge != Some(edge);
    *last_edge = Some(edge);
    let todo: Vec<(Lod, TexRect)> = if all { chunk_rects(&st) } else { jobs.0.clone() };
    m.raster_jobs = todo.len() as u32;
    let (scratch, ids) = &mut *sc;
    let world = *ws;
    for (lod, c) in todo {
        let cells = raster_chunk(&index, c, scratch, ids, [0.0f32; 2], |e: &StaticEntry, cc: &mut ChunkCells<[f32; 2]>| {
            let Ok((rb, shape)) = statics.get(e.entity) else { return };
            let cov = Coverage::new(e.pos, e.size, Lod::L3, world);
            for (x, y) in cov.rect.cells() {
                let Some(cell) = cc.at(IVec2::new(x, y)) else { continue };
                let v = rb.density * static_deposit(&cov, shape.copied(), e, x, y, edge);
                for cl in rb.layers.layers() {
                    // Overlapping statics add up, as in v0; only the reduction to a coarser level takes the Max.
                    cell[cl as usize] += v;
                }
            }
        });
        let shift = lod.shift();
        let cpt = lod.cells_per_texel() as i32;
        let n = CHUNK_CELLS / cpt;
        let origin = IVec2::new(c.x0 >> shift, c.y0 >> shift);
        for ty in 0..n {
            for tx in 0..n {
                let mut mx = [0.0f32; 2];
                for j in 0..cpt {
                    for i in 0..cpt {
                        let s = cells[((ty * cpt + j) * CHUNK_CELLS + tx * cpt + i) as usize];
                        mx[0] = mx[0].max(s[0]);
                        mx[1] = mx[1].max(s[1]);
                    }
                }
                for cl in 0..2 {
                    *base.density[cl].texel_mut(lod, origin + IVec2::new(tx, ty)) = mx[cl];
                }
            }
        }
    }
}

/// Every tick: DensityMap[k] = StaticBase.density[k] + MovingDensity[k], on every active level (rows in parallel).
pub fn density_sum_system(st: Res<LodState>, base: Res<StaticBase>, moving: Res<MovingDensity>, mut map: ResMut<DensityMap>) {
    let pool = ComputeTaskPool::get_or_init(TaskPool::new);
    for c in 0..2 {
        for k in Lod::ALL {
            if !st.levels[k.0 as usize].active {
                continue;
            }
            let side = st.texels(k).x as usize;
            if side == 0 {
                continue;
            }
            let b = base.density[c].level(k);
            let mv = moving.layers[c].level(k);
            map.layers[c].level_mut(k).par_chunk_map_mut(pool, side, |row, out| {
                let off = row * side;
                for (i, o) in out.iter_mut().enumerate() {
                    *o = b[off + i] + mv[off + i];
                }
            });
        }
    }
}

