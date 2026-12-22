//! The world DNA map: per collision layer, a few slots per texel at every level, each holding a sample index.
//! A sample is one spray: the DNA entity of the male, the square it covers (in cells) and when it expires. Samples are
//! plain data in a free-list slab, not entities. A texel's share of a sample is the part of its cells the square
//! covers. map_ensure_system rebuilds the map when the camera moves, spray_system stamps, expire_system frees.
//! Blind: it never looks at who stands in a cell.

use bevy_ecs::entity::Entity;
use bevy_ecs::message::{MessageReader, MessageWriter};
use bevy_ecs::prelude::{Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_math::UVec2;
use bevy_platform::time::Instant;
use ln_core::{secs_to_ticks, to_texel, IVec2, Lod, SimTick};
use actions::{SpawnKind, SpawnRequest};
use lod::{ChunksExposed, LodSlots, LodState};
use maps::grid::{clamp_to_world, TexRect};
use maps::raster::CHUNK_CELLS;
use maps::{collision_of, CollisionLayer};
use stats::DnaRef;

use crate::aging::{is_mature, Age, Aging};
use crate::chain::{ChainKind, Dna};
use crate::genes::{Gene, MaleGene};
use crate::plugin::{DnaConfig, DnaMetrics};
use crate::repro::{DnaMissing, DnaStep};

/// Slots per texel for levels 0..=3. Coarse texels collect the sprays of many cells, so they get longer lists.
pub const SLOTS: [u8; 4] = [16, 8, 4, 3];
/// Samples one layer's overflow list holds. Past that a sample is dropped and counted.
pub const OVERFLOW: usize = 1024;

/// A sprayed DNA on a square of cells.
#[derive(Clone, Debug)]
pub struct Sample {
    /// The DNA entity of the male who sprayed it (his DnaRef when he sprayed).
    pub dna: Entity,
    /// The sprayed square, in cells, clipped to the world.
    pub rect: TexRect,
    pub layer: CollisionLayer,
    /// SimTick at or after which expire_system frees it.
    pub expires: u64,
    /// Spray order: a larger stamp is newer.
    pub stamp: u64,
}

/// The sample's value in one texel: the cells of its square inside the texel / the cells in the texel. 0..=1.
pub fn share(rect: TexRect, lod: Lod, texel: IVec2) -> f32 {
    let cells = lod.texel_rect(texel);
    let w = (rect.x1.min(cells.x1) - rect.x0.max(cells.x0)).max(0);
    let h = (rect.y1.min(cells.y1) - rect.y0.max(cells.y0)).max(0);
    let n = lod.cells_per_texel();
    (w * h) as f32 / (n * n) as f32
}

fn sides_of(st: &LodState) -> [UVec2; 4] {
    Lod::ALL.map(|l| st.texels(l))
}

/// Each chunk's finest level + 1, in row-major chunk order (0 never). A chunk lies in one zone, so its origin decides.
fn chunk_hi(st: &LodState) -> Vec<u8> {
    let cw = st.world.w.div_ceil(CHUNK_CELLS as u32) as i32;
    let ch = st.world.h.div_ceil(CHUNK_CELLS as u32) as i32;
    (0..cw * ch).map(|c| st.hi_at(IVec2::new(c % cw * CHUNK_CELLS, c / cw * CHUNK_CELLS)).0 + 1).collect()
}

/// The texels of a level that a rect of cells covers (cells are whole chunks, so the rect is exact).
fn texels_rect(cells: TexRect, lod: Lod) -> TexRect {
    let s = lod.shift();
    TexRect { x0: cells.x0 >> s, y0: cells.y0 >> s, x1: cells.x1 >> s, y1: cells.y1 >> s }
}

/// Whether a texel of a level lies in one of the regions (level, texels).
fn in_regions(regions: &[(Lod, TexRect)], lod: Lod, t: IVec2) -> bool {
    regions.iter().any(|(k, r)| *k == lod && t.x >= r.x0 && t.x < r.x1 && t.y >= r.y0 && t.y < r.y1)
}

/// Calls f(level, texel) for every texel that a cell of rect has at its level: each level the cell has (LodState::has).
/// Texels never straddle zones, so the first cell of a texel's part of rect decides.
fn texels_of(st: &LodState, rect: TexRect, mut f: impl FnMut(Lod, IVec2)) {
    if rect.is_empty() {
        return;
    }
    for lod in Lod::ALL {
        let t0 = lod.texel_of(IVec2::new(rect.x0, rect.y0));
        let t1 = lod.texel_of(IVec2::new(rect.x1 - 1, rect.y1 - 1));
        for ty in t0.y..=t1.y {
            for tx in t0.x..=t1.x {
                let t = IVec2::new(tx, ty);
                let cells = lod.texel_rect(t);
                let (x0, y0) = (cells.x0.max(rect.x0), cells.y0.max(rect.y0));
                let (x1, y1) = (cells.x1.min(rect.x1), cells.y1.min(rect.y1));
                if x0 >= x1 || y0 >= y1 {
                    continue;
                }
                if st.has(lod, IVec2::new(x0, y0)) {
                    f(lod, t);
                }
            }
        }
    }
}

#[derive(Resource)]
pub struct DnaMap {
    /// Per collision layer: sample indices in each texel, at every level.
    slots: [LodSlots<u32>; 2],
    /// The texture sizes the slots were made for.
    sides: [UVec2; 4],
    /// The LOD generation the map was built for.
    generation: u32,
    /// Each chunk's finest level + 1 at the last build or update (see chunk_hi).
    hi: Vec<u8>,
    samples: Vec<Option<Sample>>,
    free: Vec<u32>,
    next_stamp: u64,
}

impl DnaMap {
    /// An empty map for the state's textures. rebuild resizes it when they change (the first run does).
    pub fn new(st: &LodState) -> Self {
        Self {
            slots: [Self::slots_for(st), Self::slots_for(st)],
            sides: sides_of(st),
            generation: st.generation,
            hi: Vec::new(),
            samples: Vec::new(),
            free: Vec::new(),
            next_stamp: 0,
        }
    }

    fn slots_for(st: &LodState) -> LodSlots<u32> {
        LodSlots::new(st, SLOTS, OVERFLOW)
    }

    /// The level has a texture here. False before the first rebuild (the state is built at start-up, the map sized on the
    /// first tick): reads are empty then, and rebuild stamps every live sample.
    fn ready(&self, lod: Lod) -> bool {
        self.sides[lod.0 as usize].x > 0
    }

    /// Samples alive (stored, not yet freed).
    pub fn alive(&self) -> usize {
        self.samples.len() - self.free.len()
    }

    pub fn sample(&self, idx: u32) -> Option<&Sample> {
        self.samples.get(idx as usize)?.as_ref()
    }

    /// Stores a sample of dna's square (clipped to the world) and writes its index into every texel it covers, at every
    /// level its cells have. None when the square is off the map.
    pub fn stamp(&mut self, st: &LodState, dna: Entity, rect: TexRect, layer: CollisionLayer, expires: u64) -> Option<u32> {
        let rect = rect.clip(st.world);
        if rect.is_empty() {
            return None;
        }
        self.next_stamp += 1;
        let sample = Sample { dna, rect, layer, expires, stamp: self.next_stamp };
        let idx = match self.free.pop() {
            Some(i) => {
                self.samples[i as usize] = Some(sample);
                i
            }
            None => {
                self.samples.push(Some(sample));
                (self.samples.len() - 1) as u32
            }
        };
        self.write(st, idx, None);
        Some(idx)
    }

    /// Writes a stored sample's index into its texels, at every level. With regions, only into the texels inside them.
    fn write(&mut self, st: &LodState, idx: u32, regions: Option<&[(Lod, TexRect)]>) {
        let Some(s) = self.samples.get(idx as usize).and_then(|s| s.as_ref()) else { return };
        let (rect, c) = (s.rect, s.layer as usize);
        let (slots, sides) = (&mut self.slots[c], self.sides);
        texels_of(st, rect, |lod, t| {
            if sides[lod.0 as usize].x > 0 && regions.is_none_or(|r| in_regions(r, lod, t)) {
                slots.push(lod, t, idx);
            }
        });
    }

    /// Takes the sample out: its index is removed from every texel it covers, and the index is reused.
    pub fn remove(&mut self, st: &LodState, idx: u32) -> Option<Sample> {
        let s = self.samples.get_mut(idx as usize)?.take()?;
        let (slots, sides) = (&mut self.slots[s.layer as usize], self.sides);
        texels_of(st, s.rect, |lod, t| {
            if sides[lod.0 as usize].x > 0 {
                slots.remove(lod, t, |v| *v == idx);
            }
        });
        self.free.push(idx);
        Some(s)
    }

    /// Adds (sample index, share) for every sample in the footprint's texels, at the cells' finest level: one entry per
    /// texel and sample, so a sample across several texels appears several times.
    pub fn candidates(&self, st: &LodState, layer: CollisionLayer, footprint: TexRect, out: &mut Vec<(u32, f32)>) {
        if footprint.is_empty() {
            return;
        }
        let c = layer as usize;
        for lod in Lod::ALL.into_iter().filter(|&l| self.ready(l)) {
            let t0 = lod.texel_of(IVec2::new(footprint.x0, footprint.y0));
            let t1 = lod.texel_of(IVec2::new(footprint.x1 - 1, footprint.y1 - 1));
            for ty in t0.y..=t1.y {
                for tx in t0.x..=t1.x {
                    let t = IVec2::new(tx, ty);
                    let cells = lod.texel_rect(t);
                    let (x0, y0) = (cells.x0.max(footprint.x0), cells.y0.max(footprint.y0));
                    let (x1, y1) = (cells.x1.min(footprint.x1), cells.y1.min(footprint.y1));
                    if x0 >= x1 || y0 >= y1 || st.hi_at(IVec2::new(x0, y0)) != lod {
                        continue;
                    }
                    for idx in self.slots[c].iter(lod, t) {
                        if let Some(s) = self.sample(idx) {
                            out.push((idx, share(s.rect, lod, t)));
                        }
                    }
                }
            }
        }
    }

    /// Every stored sample (for the testbed).
    pub fn iter_samples(&self) -> impl Iterator<Item = &Sample> + '_ {
        self.samples.iter().flatten()
    }

    /// The samples stored in one texel of a level (for the testbed). The level must be one the texel's cells have.
    pub fn samples_in(&self, layer: CollisionLayer, lod: Lod, texel: IVec2) -> impl Iterator<Item = &Sample> + '_ {
        let slots = self.ready(lod).then(|| self.slots[layer as usize].iter(lod, texel));
        slots.into_iter().flatten().filter_map(move |i| self.sample(i))
    }

    /// Frees every sample whose expiry tick has come. Returns how many.
    pub fn expire(&mut self, st: &LodState, tick: u64) -> u32 {
        let due: Vec<u32> = self
            .samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().filter(|s| s.expires <= tick).map(|_| i as u32))
            .collect();
        for &i in &due {
            self.remove(st, i);
        }
        due.len() as u32
    }

    /// Makes the textures match st, clears every level and stamps the live samples again. Their order and expiry stay.
    pub fn rebuild(&mut self, st: &LodState) {
        let sides = sides_of(st);
        if sides != self.sides {
            self.slots = [Self::slots_for(st), Self::slots_for(st)];
            self.sides = sides;
        }
        for s in self.slots.iter_mut() {
            s.ensure(st);
            for lod in Lod::ALL {
                s.clear_level(lod);
            }
        }
        for idx in 0..self.samples.len() {
            if self.samples[idx].is_some() {
                self.write(st, idx as u32, None);
            }
        }
        self.generation = st.generation;
        self.hi = chunk_hi(st);
    }

    /// Brings the map up to st after the camera moved. A full rebuild only when the texture sizes, the LOD generation or
    /// the chunk count change. Otherwise the exposed windows and the chunks whose finest level changed are cleared on
    /// their levels, and only the samples inside them are written again.
    pub fn update(&mut self, st: &LodState, exposed: &[ChunksExposed]) {
        let hi = chunk_hi(st);
        if self.sides != sides_of(st) || self.generation != st.generation || self.hi.len() != hi.len() {
            self.rebuild(st);
            return;
        }
        let cw = st.world.w.div_ceil(CHUNK_CELLS as u32) as i32;
        let mut regions: Vec<(Lod, TexRect)> = exposed.iter().map(|e| (e.lod, texels_rect(e.rect, e.lod))).collect();
        for (c, (&h, old)) in hi.iter().zip(self.hi.iter_mut()).enumerate() {
            if h == *old {
                continue;
            }
            *old = h;
            let c = c as i32;
            let (x0, y0) = (c % cw * CHUNK_CELLS, c / cw * CHUNK_CELLS);
            let cells = TexRect { x0, y0, x1: x0 + CHUNK_CELLS, y1: y0 + CHUNK_CELLS };
            regions.extend(Lod::ALL.map(|lod| (lod, texels_rect(cells, lod))));
        }
        // A texel outside a level's window has no texel there: its slot is the one of a texel inside the window
        // (the textures wrap), so regions are cut to the windows.
        for (lod, r) in regions.iter_mut() {
            let w = texels_rect(st.window_rect(*lod), *lod);
            *r = TexRect { x0: r.x0.max(w.x0), y0: r.y0.max(w.y0), x1: r.x1.min(w.x1), y1: r.y1.min(w.y1) };
        }
        regions.retain(|(_, r)| !r.is_empty());
        if regions.is_empty() {
            return;
        }
        for (lod, r) in &regions {
            for s in self.slots.iter_mut() {
                s.clear_texels(*lod, *r);
            }
        }
        for idx in 0..self.samples.len() {
            if self.samples[idx].is_some() {
                self.write(st, idx as u32, Some(&regions));
            }
        }
    }

    /// Entries past the inline slots (all layers, all levels).
    pub fn overflow(&self) -> usize {
        self.slots.iter().map(|s| Lod::ALL.iter().map(|&l| s.overflow_len(l)).sum::<usize>()).sum()
    }

    /// Entries lost because the overflow list was full (all layers).
    pub fn dropped(&self) -> u32 {
        self.slots.iter().map(|s| s.dropped).sum()
    }

    /// Bytes per level (index = level 0..=3), all layers.
    pub fn bytes_per_level(&self) -> [usize; 4] {
        let mut out = [0usize; 4];
        for s in &self.slots {
            for (k, b) in s.bytes().into_iter().enumerate() {
                out[k] += b;
            }
        }
        out
    }
}

/// Runs first in DnaSet::Spray. Brings the map up to the camera: a full rebuild when the textures change, else only the
/// exposed windows and the changed chunks are refilled (DnaMap::update).
pub fn map_ensure_system(st: Res<LodState>, mut map: ResMut<DnaMap>, mut exposed: MessageReader<ChunksExposed>) {
    let msgs: Vec<ChunksExposed> = exposed.read().copied().collect();
    map.update(&st, &msgs);
}

/// Stamps one sample per SpawnRequest of kind Dna: the parent's DNA, on a spray_size square at the request's
/// position. A parent without DNA sprays nothing (failed_sprays). A parent not yet mature sprays nothing either
/// (immature_sprays): the action layer does not know ages. Single thread (sprays are rare).
pub fn spray_system(
    mut map: ResMut<DnaMap>,
    tick: Res<SimTick>,
    st: Res<LodState>,
    mut requests: MessageReader<SpawnRequest>,
    refs: Query<&DnaRef>,
    dnas: Query<&Dna>,
    ages: Query<(&Age, &Aging)>,
    mut missing: MessageWriter<DnaMissing>,
    mut metrics: ResMut<DnaMetrics>,
) {
    let t0 = Instant::now();
    metrics.ms = 0.0;
    for req in requests.read() {
        if req.kind != SpawnKind::Dna {
            continue;
        }
        let Some(id) = refs.get(req.parent).ok().map(|r| r.0) else {
            missing.write(DnaMissing { step: DnaStep::Spray, creature: req.parent, dna: None });
            metrics.failed_sprays += 1;
            continue;
        };
        let Ok(dna) = dnas.get(id) else {
            missing.write(DnaMissing { step: DnaStep::Spray, creature: req.parent, dna: Some(id) });
            metrics.failed_sprays += 1;
            continue;
        };
        if let Ok((age, aging)) = ages.get(req.parent) {
            if !is_mature(aging, age.0) {
                metrics.immature_sprays += 1;
                continue;
            }
        }
        let male = MaleGene::from_mat(&dna.mat(ChainKind::Male, 0));
        let centre = clamp_to_world(to_texel(req.pos), st.world);
        let n = male.spray_size.max(1) as i32;
        let s = (n - 1) / 2;
        let rect = TexRect { x0: centre.x - s, y0: centre.y - s, x1: centre.x - s + n, y1: centre.y - s + n };
        let expires = tick.0 + secs_to_ticks(male.sample_life) as u64;
        if map.stamp(&st, id, rect, collision_of(req.layer.group()), expires).is_some() {
            metrics.sprays += 1;
        }
    }
    metrics.samples_alive = map.alive();
    metrics.overflow = map.overflow();
    metrics.dropped = map.dropped();
    metrics.bytes_per_level = map.bytes_per_level();
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Frees expired samples, every expire_every_ticks.
pub fn expire_system(tick: Res<SimTick>, cfg: Res<DnaConfig>, st: Res<LodState>, mut map: ResMut<DnaMap>, mut metrics: ResMut<DnaMetrics>) {
    if tick.0 % cfg.expire_every_ticks.max(1) as u64 != 0 {
        return;
    }
    let t0 = Instant::now();
    map.expire(&st, tick.0);
    metrics.samples_alive = map.alive();
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}
