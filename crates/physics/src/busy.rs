//! The chunks (64 x 64 cells) where the density can have changed this tick: near a moving body, now or at the last tick,
//! and near a rock that changed. Only they are cleared, filled, added up and pushed out, so an empty part of a large
//! world costs nothing.

use bevy_ecs::prelude::{Local, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use ln_core::{clock_speed, last_tick_of_frame, speed_every, SpeedCadence, Lod, SimTick, TexRect, Transform2, WorldSize};
use lod::LodState;
use maps::raster::CHUNK_CELLS;
use maps::{MapStatic, RasterJobs};

use crate::components::{Dynamic, RigidBody};
use crate::config::PhysicsConfig;
use crate::plugin::PHYSICS_DIV;
use crate::push_out::Coverage;

/// Cells of the coarsest texel. A body changes whole texels of it, and the push reads one texel further.
const COARSE: i32 = 8;

#[derive(Resource, Default)]
pub struct BusyChunks {
    /// What the maps were built with. Everything is redone when it changes.
    seen: Option<(LodState, PhysicsConfig)>,
    /// Chunks near a moving body, at the last redo.
    moving: Vec<u32>,
    /// Chunks to redo this tick, in cells.
    pub todo: Vec<TexRect>,
    /// Index of each entry of `todo`.
    ids: Vec<u32>,
    marked: Vec<bool>,
    /// Largest density of each chunk when it was last redone.
    max: Vec<f32>,
    /// Rocks changed on ticks without a redo (cells).
    pending: Vec<TexRect>,
}

impl BusyChunks {
    fn mark(&mut self, r: TexRect, world: WorldSize) {
        let (cw, _) = chunks(world);
        let near = TexRect {
            x0: r.x0.div_euclid(COARSE) * COARSE,
            y0: r.y0.div_euclid(COARSE) * COARSE,
            x1: (r.x1 + COARSE - 1).div_euclid(COARSE) * COARSE,
            y1: (r.y1 + COARSE - 1).div_euclid(COARSE) * COARSE,
        }
        .expand(COARSE)
        .clip(world);
        if near.is_empty() {
            return;
        }
        for y in near.y0 / CHUNK_CELLS..=(near.y1 - 1) / CHUNK_CELLS {
            for x in near.x0 / CHUNK_CELLS..=(near.x1 - 1) / CHUNK_CELLS {
                self.add((y * cw + x) as u32);
            }
        }
    }

    fn add(&mut self, c: u32) {
        if !std::mem::replace(&mut self.marked[c as usize], true) {
            self.ids.push(c);
        }
    }

    /// Stores the largest density of a redone chunk. `i` is its place in `todo`.
    pub fn set_max(&mut self, i: usize, v: f32) {
        self.max[self.ids[i] as usize] = v;
    }

    /// The largest density in the world.
    pub fn max_density(&self) -> f32 {
        self.max.iter().copied().fold(0.0, f32::max)
    }
}

fn chunks(ws: WorldSize) -> (i32, i32) {
    (ws.w.div_ceil(CHUNK_CELLS as u32) as i32, ws.h.div_ceil(CHUNK_CELLS as u32) as i32)
}

/// The part of a chunk (a rect in cells) that a level's texture holds, in that level's texels. None when it holds none.
pub fn texels_in(st: &LodState, k: Lod, chunk: TexRect) -> Option<TexRect> {
    let w = st.window_rect(k);
    if !chunk.intersects(w) {
        return None;
    }
    let s = k.shift();
    Some(TexRect {
        x0: chunk.x0.max(w.x0) >> s,
        y0: chunk.y0.max(w.y0) >> s,
        x1: chunk.x1.min(w.x1) >> s,
        y1: chunk.y1.min(w.y1) >> s,
    })
}

/// Every tick, before the fill: lists the chunks to redo, on the ticks the fill runs. On the others it keeps the
/// changed rocks for the next one.
pub fn busy_system(
    cfg: Res<PhysicsConfig>,
    st: Res<LodState>,
    ws: Res<WorldSize>,
    jobs: Res<RasterJobs>,
    tick: Res<SimTick>,
    virt: Option<Res<bevy_time::Time<bevy_time::Virtual>>>,
    fixed: Option<Res<bevy_time::Time<bevy_time::Fixed>>>,
    mut cadence: Local<SpeedCadence>,
    mut busy: ResMut<BusyChunks>,
    q: Query<&Transform2, (With<Dynamic>, With<RigidBody>, Without<MapStatic>)>,
) {
    let (busy, ws) = (&mut *busy, *ws);
    // The same cadence as the fill's every_speed_ticks(PHYSICS_DIV): fed the same ticks, it gives the same answers.
    if !cadence.due(tick.0, speed_every(clock_speed(virt.as_deref()), PHYSICS_DIV), last_tick_of_frame(fixed.as_deref())) {
        busy.pending.extend(jobs.0.iter().map(|(_, r)| *r));
        return;
    }
    let (cw, ch) = chunks(ws);
    let n = (cw * ch) as usize;
    let same = busy.marked.len() == n && busy.seen.as_ref().is_some_and(|(s, c)| *s == *st && *c == *cfg);
    busy.marked.clear();
    busy.marked.resize(n, false);
    busy.ids.clear();
    for t in &q {
        busy.mark(Coverage::new(t.pos, t.size, Lod::L3, ws).rect, ws);
    }
    let now = busy.ids.clone();
    if same {
        for c in std::mem::take(&mut busy.moving) {
            busy.add(c);
        }
        for r in std::mem::take(&mut busy.pending).into_iter().chain(jobs.0.iter().map(|(_, r)| *r)) {
            busy.mark(r, ws);
        }
    } else {
        busy.seen = Some((st.clone(), *cfg));
        busy.max = vec![0.0; n];
        busy.pending.clear();
        (0..n as u32).for_each(|c| busy.add(c));
    }
    busy.moving = now;
    busy.todo.clear();
    busy.todo.extend(busy.ids.iter().map(|&c| {
        let (x, y) = (c as i32 % cw * CHUNK_CELLS, c as i32 / cw * CHUNK_CELLS);
        TexRect { x0: x, y0: y, x1: x + CHUNK_CELLS, y1: y + CHUNK_CELLS }
    }));
}
