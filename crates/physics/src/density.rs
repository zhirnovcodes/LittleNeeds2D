//! Density (2.1): the moving bodies' part (MovingDensity), the statics rasterised per job (Max), and the sum that
//! DensityMap holds at every level.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use bevy_platform::time::Instant;
use ln_core::{IVec2, Lod, TexRect, Transform2, Vec2, WorldSize};
use lod::{LodState, LodTex, LodValue, Reduce};
use maps::raster::{raster_chunk, ChunkCells, CHUNK_CELLS};
use maps::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use maps::{blob_depth, BlobShape, DensityMap, MapStatic, RasterJobs, StaticBase, StaticEntry, StaticIndex};

use crate::busy::{texels_in, BusyChunks};
use crate::components::{Dynamic, RigidBody};
use crate::config::PhysicsConfig;
use crate::plugin::PhysicsMetrics;
use crate::push_out::Coverage;

/// The moving part of the density, per level, redone every tick. DensityMap = StaticBase.density + this.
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
        // The cells the covered texels hold: when they all have one hi level, no texel needs its own test.
        let sh = k.shift();
        let cells = TexRect { x0: cov.rect.x0 << sh, y0: cov.rect.y0 << sh, x1: cov.rect.x1 << sh, y1: cov.rect.y1 << sh };
        let uniform = st.uniform_hi(cells);
        if uniform.is_some_and(|h| h != k) {
            continue;
        }
        let checked = uniform.is_none();
        for (x, y) in cov.rect.cells() {
            let t = IVec2::new(x, y);
            let r = k.texel_rect(t);
            let cell = IVec2::new(r.x0, r.y0);
            if checked && st.hi_at(cell) != k {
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

/// Every tick: in the busy chunks, clears the moving part, adds every moving body through the tile phases, then
/// downsamples (Mean) down to level 0.
#[allow(clippy::too_many_arguments)]
pub fn density_fill_system(
    cfg: Res<PhysicsConfig>,
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    busy: Res<BusyChunks>,
    mut moving: ResMut<MovingDensity>,
    mut bins: Local<TileBins<Payload>>,
    mut m: ResMut<PhysicsMetrics>,
    q: Query<(Entity, &Transform2, &RigidBody), (With<Dynamic>, Without<MapStatic>)>,
) {
    let t0 = Instant::now();
    for l in moving.layers.iter_mut() {
        if busy.todo.len() as u32 == chunk_count(&ws) {
            for k in Lod::ALL {
                l.clear_level(k);
            }
            continue;
        }
        for &c in &busy.todo {
            for k in Lod::ALL {
                for_rows(l, &st, k, c, |row| row.fill(0.0));
            }
        }
    }
    bins.rebuild(*ws, 1, q.iter().map(|(e, t, rb)| (e, t.layer, t.pos, t.size, (rb.density, rb.layers, t.pos, t.size))));
    m.bodies = bins.len() as u32;
    m.oversize = bins.oversize.len() as u32;
    let edge = cfg.edge_share;
    let world = *ws;
    run_fill(world, &bins, *mode, |it, w| add_moving(&mut moving.layers, &st, world, it, w, edge));
    for l in moving.layers.iter_mut() {
        for &c in &busy.todo {
            raise_chunk(l, &st, c);
        }
    }
    m.density_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Number of chunks in the world.
fn chunk_count(ws: &WorldSize) -> u32 {
    ws.w.div_ceil(CHUNK_CELLS as u32) * ws.h.div_ceil(CHUNK_CELLS as u32)
}

/// Calls f with each row of a level's texels in one chunk. A chunk never wraps inside a texture, so a row is one slice.
fn for_rows(l: &mut LodTex<f32>, st: &LodState, k: Lod, chunk: TexRect, mut f: impl FnMut(&mut [f32])) {
    let Some(r) = texels_in(st, k, chunk) else { return };
    for y in r.y0..r.y1 {
        let i = l.idx(k, IVec2::new(r.x0, y));
        f(&mut l.level_mut(k)[i..i + r.w() as usize]);
    }
}

/// Rebuilds the levels below a chunk's finest one, each texel as the mean of its four finer ones. A chunk lies in one zone.
/// Works on row slices: a chunk's texels never wrap inside a texture (a row that would falls back to per-texel reads).
fn raise_chunk(l: &mut LodTex<f32>, st: &LodState, chunk: TexRect) {
    let mut row: Vec<f32> = Vec::new();
    for k in (1..=st.hi_at(IVec2::new(chunk.x0, chunk.y0)).0).rev().map(Lod) {
        let up = Lod(k.0 - 1);
        let Some(r) = texels_in(st, up, chunk) else { continue };
        let w = r.w() as usize;
        let sw = l.side(k).x as usize;
        for y in r.y0..r.y1 {
            let i0 = l.idx(k, IVec2::new(2 * r.x0, 2 * y));
            let i1 = l.idx(k, IVec2::new(2 * r.x0, 2 * y + 1));
            row.clear();
            if sw > 0 && i0 % sw + 2 * w <= sw && i1 % sw + 2 * w <= sw {
                let src = l.level(k);
                let (a, b) = (&src[i0..i0 + 2 * w], &src[i1..i1 + 2 * w]);
                row.extend((0..w).map(|x| (a[2 * x] + a[2 * x + 1] + b[2 * x] + b[2 * x + 1]) / 4.0));
            } else {
                for x in r.x0..r.x1 {
                    let t = IVec2::new(x, y);
                    let four = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE].map(|d| *l.texel_ref(k, t * 2 + d));
                    row.push(f32::reduce(Reduce::Mean, four));
                }
            }
            let d = l.idx(up, IVec2::new(r.x0, y));
            if l.side(up).x as usize - d % l.side(up).x as usize >= w {
                l.level_mut(up)[d..d + w].copy_from_slice(&row);
            } else {
                for (j, v) in row.iter().enumerate() {
                    *l.texel_mut(up, IVec2::new(r.x0 + j as i32, y)) = *v;
                }
            }
        }
    }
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

/// Every tick: DensityMap[k] = StaticBase.density[k] + MovingDensity[k] in the busy chunks, on every active level. Raises
/// DensityMap.version and lists the busy chunks in DensityMap.changed.
pub fn density_sum_system(
    st: Res<LodState>,
    busy: Res<BusyChunks>,
    base: Res<StaticBase>,
    moving: Res<MovingDensity>,
    mut map: ResMut<DensityMap>,
) {
    map.version += 1;
    map.changed.clear();
    map.changed.extend_from_slice(&busy.todo);
    for c in 0..2 {
        for (&chunk, k) in busy.todo.iter().flat_map(|r| Lod::ALL.map(|k| (r, k))) {
            let Some(r) = texels_in(&st, k, chunk) else { continue };
            let (b, mv) = (base.density[c].level(k), moving.layers[c].level(k));
            for y in r.y0..r.y1 {
                let i = map.layers[c].idx(k, IVec2::new(r.x0, y));
                let row = i..i + r.w() as usize;
                for ((o, b), m) in map.layers[c].level_mut(k)[row.clone()].iter_mut().zip(&b[row.clone()]).zip(&mv[row]) {
                    *o = b + m;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lod::{LodSettings, Viewport};

    /// The per-texel rule raise_chunk replaced.
    fn raise_reference(l: &mut LodTex<f32>, st: &LodState, chunk: TexRect) {
        for k in (1..=st.hi_at(IVec2::new(chunk.x0, chunk.y0)).0).rev().map(Lod) {
            let up = Lod(k.0 - 1);
            let Some(r) = texels_in(st, up, chunk) else { continue };
            for (x, y) in r.cells() {
                let t = IVec2::new(x, y);
                let four = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE].map(|d| *l.texel_ref(k, t * 2 + d));
                *l.texel_mut(up, t) = f32::reduce(Reduce::Mean, four);
            }
        }
    }

    /// raise_chunk gives the same bits as the per-texel mean, on every chunk of a small world.
    #[test]
    fn raise_chunk_equals_per_texel_reference() {
        let s = LodSettings::default();
        let world = WorldSize { w: 512, h: 512 };
        let vp = Viewport { centre: Vec2::new(25.6, 25.6), size_m: Vec2::ZERO, zoom: s.zoom_min };
        let st = LodState::build(&s, world, &vp);
        let mut a = LodTex::new(&st, 0.0f32);
        for k in Lod::ALL {
            for (i, v) in a.level_mut(k).iter_mut().enumerate() {
                *v = ((i * 2654435761usize) % 1000) as f32 * 0.37 + k.0 as f32;
            }
        }
        let mut b = LodTex::new(&st, 0.0f32);
        b.copy_from(&a);
        let c = st.chunk as i32;
        for cy in 0..(512 / c) {
            for cx in 0..(512 / c) {
                let chunk = TexRect { x0: cx * c, y0: cy * c, x1: cx * c + c, y1: cy * c + c };
                raise_chunk(&mut a, &st, chunk);
                raise_reference(&mut b, &st, chunk);
            }
        }
        for k in Lod::ALL {
            let same = a.level(k).iter().zip(b.level(k)).all(|(x, y)| x.to_bits() == y.to_bits());
            assert!(same, "level {} differs", k.0);
        }
    }
}
