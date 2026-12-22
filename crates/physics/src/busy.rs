//! The chunks (64 x 64 cells) where the density can have changed this tick: near a moving body, now or at the last tick,
//! near a rock that changed, inside a window that was just exposed, and where a chunk's finest level changed. Only they
//! are cleared, filled, added up and pushed out, so an empty part of a large world costs nothing and a camera move
//! redoes only the chunks it changed.

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Local, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use ln_core::{clock_speed, last_tick_of_frame, speed_every, IVec2, SpeedCadence, Lod, SimTick, TexRect, Transform2, WorldSize};
use lod::{ChunksExposed, LodState};
use maps::raster::CHUNK_CELLS;
use maps::{MapStatic, RasterJobs};

use crate::components::{Dynamic, RigidBody};
use crate::config::PhysicsConfig;
use crate::plugin::PHYSICS_DIV;
use crate::push_out::Coverage;

/// Cells of the coarsest texel. A body changes whole texels of it, and the push reads one texel further.
const COARSE: i32 = 8;

/// What the maps were built with: the LOD generation, enabled, chunk and shift, and the physics config. A change of any
/// of them redoes every chunk.
type Seen = (u32, bool, u32, u8, PhysicsConfig);

#[derive(Resource, Default)]
pub struct BusyChunks {
    /// What the maps were built with. Everything is redone when it changes.
    seen: Option<Seen>,
    /// Per chunk, its finest level + 1 at the last redo; 0 = never. A chunk whose level changed is redone.
    hi: Vec<u8>,
    /// Chunks near a moving body, at the last redo.
    moving: Vec<u32>,
    /// Chunks to redo this tick, in cells.
    pub todo: Vec<TexRect>,
    /// Index of each entry of `todo`.
    ids: Vec<u32>,
    marked: Vec<bool>,
    /// Largest density of each chunk when it was last redone.
    max: Vec<f32>,
    /// Rasters (changed rocks, exposed windows) on ticks without a redo (cells, whole chunks).
    pending: Vec<TexRect>,
}

impl BusyChunks {
    /// Marks the chunks near a rect of cells (a rock or a body), with a margin of COARSE cells.
    fn mark(&mut self, r: TexRect, world: WorldSize) {
        let near = TexRect {
            x0: r.x0.div_euclid(COARSE) * COARSE,
            y0: r.y0.div_euclid(COARSE) * COARSE,
            x1: (r.x1 + COARSE - 1).div_euclid(COARSE) * COARSE,
            y1: (r.y1 + COARSE - 1).div_euclid(COARSE) * COARSE,
        }
        .expand(COARSE)
        .clip(world);
        self.add_chunks_in(near, world);
    }

    /// Marks every chunk that a rect of cells overlaps, with no margin.
    fn add_chunks_in(&mut self, r: TexRect, world: WorldSize) {
        let (cw, _) = chunks(world);
        let r = r.clip(world);
        if r.is_empty() {
            return;
        }
        for y in r.y0 / CHUNK_CELLS..=(r.y1 - 1) / CHUNK_CELLS {
            for x in r.x0 / CHUNK_CELLS..=(r.x1 - 1) / CHUNK_CELLS {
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

/// The finest level of a chunk, + 1, as stored in BusyChunks::hi.
fn hi_of(st: &LodState, c: u32, cw: i32) -> u8 {
    let (x, y) = (c as i32 % cw * CHUNK_CELLS, c as i32 / cw * CHUNK_CELLS);
    st.hi_at(IVec2::new(x, y)).0 + 1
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
/// changed rocks and exposed windows for the next one. A full redo happens only when the LOD generation, the shift,
/// the chunk size or the physics config changes; otherwise a chunk is redone when it is exposed, when its finest
/// level changed, or when it is near a moving body or a changed rock.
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
    mut exposed: MessageReader<ChunksExposed>,
    q: Query<&Transform2, (With<Dynamic>, With<RigidBody>, Without<MapStatic>)>,
) {
    let (busy, ws) = (&mut *busy, *ws);
    // Read on every tick, so the messages of a skipped tick are kept for the next redo.
    let exposed: Vec<TexRect> = exposed.read().map(|e| e.rect).collect();
    // The same cadence as the fill's every_speed_ticks(PHYSICS_DIV): fed the same ticks, it gives the same answers.
    if !cadence.due(tick.0, speed_every(clock_speed(virt.as_deref()), PHYSICS_DIV), last_tick_of_frame(fixed.as_deref())) {
        busy.pending.extend(jobs.0.iter().map(|(_, r)| *r));
        busy.pending.extend(exposed);
        return;
    }
    let (cw, ch) = chunks(ws);
    let n = (cw * ch) as usize;
    let key: Seen = (st.generation, st.enabled, st.chunk, st.shift, *cfg);
    let same = busy.marked.len() == n && busy.hi.len() == n && busy.seen == Some(key);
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
        // Changed rocks and exposed windows, with the COARSE margin: the push-out of a neighbouring chunk reads one texel
        // into them.
        for r in std::mem::take(&mut busy.pending).into_iter().chain(jobs.0.iter().map(|(_, r)| *r)).chain(exposed) {
            busy.mark(r, ws);
        }
        for c in 0..n as u32 {
            let h = hi_of(&st, c, cw);
            if busy.hi[c as usize] != h {
                busy.hi[c as usize] = h;
                busy.add(c);
            }
        }
    } else {
        busy.seen = Some(key);
        busy.max = vec![0.0; n];
        busy.pending.clear();
        busy.hi = (0..n as u32).map(|c| hi_of(&st, c, cw)).collect();
        (0..n as u32).for_each(|c| busy.add(c));
    }
    busy.moving = now;
    busy.todo.clear();
    busy.todo.extend(busy.ids.iter().map(|&c| {
        let (x, y) = (c as i32 % cw * CHUNK_CELLS, c as i32 / cw * CHUNK_CELLS);
        TexRect { x0: x, y0: y, x1: x + CHUNK_CELLS, y1: y + CHUNK_CELLS }
    }));
}
