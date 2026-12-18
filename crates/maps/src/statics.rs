//! Statics: entities that never move. Rocks (MapStatic on Ground or Crowd) set the 1-bit RockBits map (rocks.rs);
//! static comfort is baked into the comfort baseline. Grass is never static: an entity on a grass layer
//! always goes through the grass pass, even with MapStatic. StaticIndex is a level-0 grid of which statics touch each
//! 8 x 8 cell block, so a chunk raster finds its candidates.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::lifecycle::RemovedComponents;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Added, Changed, Or, Query, Res, ResMut, With};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::{IVec2, Vec2};
use ln_core::{Lod, Render, TexRect, Transform2, WorldSize};
use lod::{ChunksExposed, LodState, LodTex};

use crate::color_map::{ColourHide, GrassHide};
use crate::comfort::ComfortSource;
use crate::cover::TexelCover;
use crate::grid::footprint_raw;
use crate::plugin::MapsMetrics;
use crate::raster::{paint_static, raster_chunk, reduce_chunk, RasterScratch, StaticCell, CHUNK_CELLS};
use crate::shape::BlobShape;

/// Never moves. Baked into the rock bits and the comfort baseline; skipped by the per-tick fills (but still in the
/// position hash).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct MapStatic;

/// One static, as the index snapshots it.
#[derive(Clone, Copy, Debug)]
pub struct StaticEntry {
    pub entity: Entity,
    pub layer: ln_core::Layer,
    pub pos: Vec2,
    pub size: f32,
    pub bucket: u8,
    pub hide: f32,
    pub cover: Option<TexelCover>,
    pub shape: Option<BlobShape>,
    /// Some only for non-grass statics with a ComfortSource.
    pub comfort: Option<f32>,
}

/// The baselines of the per-tick fills, per level. Comfort is rasterised; density is physics' own bake. Rocks are
/// not here: they are the 1-bit RockBits map.
/// Index 0 is the Lower group (Ground), 1 the Higher group (Crowd).
#[derive(Resource)]
pub struct StaticBase {
    pub comfort: [LodTex<f32>; 2],
    /// Written by physics' own bake system.
    pub density: [LodTex<f32>; 2],
    /// +1 after every static index rebuild and every reallocation.
    pub version: u64,
}

impl StaticBase {
    pub fn new(st: &LodState) -> Self {
        Self {
            comfort: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
            density: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
            version: 0,
        }
    }
}

/// Level-0 grid (8 x 8 cells per texel) listing the statics that touch each texel, with `static_slots` inline ids per
/// texel. Overflow is kept (sorted by texel) and counted, so nothing is lost.
#[derive(Resource)]
pub struct StaticIndex {
    /// Snapshot, rebuilt by static_index_system.
    pub entries: Vec<StaticEntry>,
    /// Statics that did not fit their texel's inline slots.
    pub overflowed: u32,
    ws: WorldSize,
    slots: u8,
    tw: i32,
    count: Vec<u8>,
    inline: Vec<u32>,
    /// (texel index, entry id), sorted by texel.
    overflow: Vec<(u32, u32)>,
    grass: Vec<u32>,
}

impl StaticIndex {
    pub fn new(ws: WorldSize, static_slots: u8) -> Self {
        let texels = (ws.w / 8) as usize * (ws.h / 8) as usize;
        Self {
            entries: Vec::new(),
            overflowed: 0,
            ws,
            slots: static_slots,
            tw: (ws.w / 8) as i32,
            count: vec![0; texels],
            inline: vec![0; texels * static_slots as usize],
            overflow: Vec::new(),
            grass: Vec::new(),
        }
    }

    /// Replaces the snapshot and lists every static in each level-0 texel its footprint touches.
    pub fn rebuild(&mut self, entries: impl Iterator<Item = StaticEntry>) {
        self.entries.clear();
        self.grass.clear();
        self.count.fill(0);
        self.overflow.clear();
        self.overflowed = 0;
        let s = self.slots as usize;
        for e in entries {
            let id = self.entries.len() as u32;
            if e.layer.is_grass() {
                self.grass.push(id);
            }
            let fp = footprint_raw(e.pos, e.size).clip(self.ws);
            if !fp.is_empty() {
                for ty in (fp.y0 >> 3)..=((fp.y1 - 1) >> 3) {
                    for tx in (fp.x0 >> 3)..=((fp.x1 - 1) >> 3) {
                        let t = (ty * self.tw + tx) as usize;
                        let n = self.count[t] as usize;
                        if n < s {
                            self.inline[t * s + n] = id;
                            self.count[t] += 1;
                        } else {
                            self.overflow.push((t as u32, id));
                            self.overflowed += 1;
                        }
                    }
                }
            }
            self.entries.push(e);
        }
        self.overflow.sort_unstable();
    }

    /// Entry ids that touch one level-0 texel (inline, then overflow).
    pub fn ids_in_texel(&self, t: IVec2, out: &mut Vec<u32>) {
        out.clear();
        let ti = (t.y * self.tw + t.x) as u32;
        let s = self.slots as usize;
        let n = self.count[ti as usize] as usize;
        out.extend_from_slice(&self.inline[ti as usize * s..ti as usize * s + n]);
        let a = self.overflow.partition_point(|e| e.0 < ti);
        out.extend(self.overflow[a..].iter().take_while(|e| e.0 == ti).map(|e| e.1));
    }

    /// Ids of every static whose footprint touches the cells (sorted, each once).
    pub fn statics_in(&self, cells: TexRect, out: &mut Vec<u32>) {
        out.clear();
        let r = cells.clip(self.ws);
        if r.is_empty() {
            return;
        }
        let mut buf = Vec::new();
        for ty in (r.y0 >> 3)..=((r.y1 - 1) >> 3) {
            for tx in (r.x0 >> 3)..=((r.x1 - 1) >> 3) {
                self.ids_in_texel(IVec2::new(tx, ty), &mut buf);
                out.extend_from_slice(&buf);
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Ids of the statics on grass layers.
    pub fn grass(&self) -> &[u32] {
        &self.grass
    }
}

/// True if a static was added, moved, re-coloured, re-covered or re-hidden, or a static was removed this tick.
pub fn statics_changed(
    added: Query<(), Added<MapStatic>>,
    moved: Query<
        (),
        (
            With<MapStatic>,
            Or<(Changed<Transform2>, Changed<Render>, Changed<ComfortSource>, Changed<BlobShape>, Changed<TexelCover>, Changed<ColourHide>)>,
        ),
    >,
    mut removed: RemovedComponents<MapStatic>,
) -> bool {
    let removed_any = removed.read().count() > 0;
    removed_any || !added.is_empty() || !moved.is_empty()
}

/// Rebuilds the index snapshot from every MapStatic and bumps the version (the rasters redo the baseline).
pub fn static_index_system(
    grass_hide: Res<GrassHide>,
    mut index: ResMut<StaticIndex>,
    mut base: ResMut<StaticBase>,
    mut m: ResMut<MapsMetrics>,
    q: Query<
        (Entity, &Transform2, &Render, Option<&ComfortSource>, Option<&TexelCover>, Option<&BlobShape>, Option<&ColourHide>),
        With<MapStatic>,
    >,
) {
    let g = grass_hide.0;
    index.rebuild(q.iter().map(|(e, t, r, c, cover, shape, hide)| {
        let default_hide = if t.layer.is_grass() {
            g
        } else if t.layer.is_collision() {
            1.0
        } else {
            0.0
        };
        let comfort = if t.layer.is_grass() { None } else { c.map(|c| c.0) };
        StaticEntry {
            entity: e,
            layer: t.layer,
            pos: t.pos,
            size: t.size,
            bucket: r.bucket(),
            hide: hide.map_or(default_hide, |h| h.0),
            cover: cover.copied(),
            shape: shape.copied(),
            comfort,
        }
    }));
    base.version += 1;
    m.statics = index.entries.len() as u32;
    m.static_overflow = index.overflowed;
}

/// What static_raster_system rasterised this tick: (level, chunk rect in cells). Cleared at the start of every
/// static_raster_system run (MapsSet::Bake, every tick). physics redoes its density on exactly these jobs.
#[derive(Resource, Default, Debug)]
pub struct RasterJobs(pub Vec<(Lod, TexRect)>);

/// Every tick: redoes the rasters of the exposed windows. When the index changed (or the textures were reallocated),
/// every active window is redone. Serial.
pub fn static_raster_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    index: Res<StaticIndex>,
    mut base: ResMut<StaticBase>,
    mut exposed: MessageReader<ChunksExposed>,
    mut m: ResMut<MapsMetrics>,
    mut jobs_out: ResMut<RasterJobs>,
    mut seen: Local<Option<(u64, u32)>>,
    mut sc: Local<RasterScratch>,
) {
    let msgs: Vec<ChunksExposed> = exposed.read().copied().collect();
    let key = (base.version, st.generation);
    let jobs: Vec<(Lod, TexRect)> = if *seen != Some(key) {
        *seen = Some(key);
        Lod::ALL.iter().filter(|l| st.levels[l.0 as usize].active).map(|&l| (l, st.window_rect(l))).collect()
    } else {
        msgs.iter().map(|e| (e.lod, e.rect)).collect()
    };
    jobs_out.0.clear();
    let chunk = CHUNK_CELLS;
    let RasterScratch { cells: scratch, ids } = &mut *sc;
    for (lod, rect) in jobs {
        let mut cy = rect.y0;
        while cy < rect.y1 {
            let mut cx = rect.x0;
            while cx < rect.x1 {
                let c = TexRect { x0: cx, y0: cy, x1: cx + chunk, y1: cy + chunk };
                let cells = raster_chunk(&index, c, scratch, ids, StaticCell::CLEAR, |e, cc| {
                    paint_static(e, cc, *ws)
                });
                let origin = IVec2::new(cx >> lod.shift(), cy >> lod.shift());
                reduce_chunk(cells, chunk, lod, |local, cf| {
                    let t = origin + local;
                    for g in 0..2 {
                        *base.comfort[g].texel_mut(lod, t) = cf[g];
                    }
                });
                m.raster_chunks += 1;
                jobs_out.0.push((lod, c));
                cx += chunk;
            }
            cy += chunk;
        }
    }
}

/// Run condition for the comfort fill: true once for each new StaticBase version.
pub fn base_version_changed(base: Res<StaticBase>, mut last: Local<u64>) -> bool {
    let changed = base.version != *last;
    *last = base.version;
    changed
}
