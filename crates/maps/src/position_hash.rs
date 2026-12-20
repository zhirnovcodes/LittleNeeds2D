//! Position hash: one sorted list per collision layer over the whole world, keyed by 8 x 8-cell bucket. Entities are
//! keyed by their centre cell. Nothing is capped or lost: a footprint that reaches far from its centre (more than
//! MARGIN) goes in a short list that every query scans.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::IVec2;
use ln_core::{Layer, Lod, TexRect, Transform2, Vec2, WorldSize};

use crate::grid::{centre_texel, clamp_to_world, footprint_from_centre, MARGIN};
use crate::plugin::MapsMetrics;
use crate::statics::{MapStatic, StaticBase};

/// Cells per bucket side.
pub const BUCKET: i32 = 8;

/// One entity in the hash: its centre cell and its clipped footprint.
#[derive(Clone, Copy, Debug)]
pub struct HashEntry {
    pub entity: Entity,
    pub cx: i32,
    pub cy: i32,
    pub fp: TexRect,
}

/// True when the footprint reaches more than MARGIN past the centre.
fn is_big(e: &HashEntry) -> bool {
    let (cx, cy) = (e.cx, e.cy);
    let far = (cx - e.fp.x0).max(e.fp.x1 - 1 - cx).max(cy - e.fp.y0).max(e.fp.y1 - 1 - cy);
    far > MARGIN
}

/// Entries sorted by bucket, with the start of every bucket.
#[derive(Default)]
struct Part {
    /// Sorted by bucket (row-major over the buckets).
    entries: Vec<HashEntry>,
    /// One start per bucket plus a sentinel.
    start: Vec<u32>,
    /// Entries whose footprint reaches more than MARGIN from the centre.
    big: Vec<u32>,
}

impl Part {
    /// Sorts the list by bucket, fills the bucket starts and marks the big entries.
    fn finish(&mut self, bw: i32, bh: i32) {
        let bucket_of = |e: &HashEntry| ((e.cy / BUCKET) * bw + e.cx / BUCKET) as usize;
        self.entries.sort_unstable_by_key(|e| bucket_of(e));
        let nb = (bw * bh) as usize;
        self.start.clear();
        self.start.resize(nb + 1, 0);
        for e in &self.entries {
            self.start[bucket_of(e) + 1] += 1;
        }
        for b in 0..nb {
            self.start[b + 1] += self.start[b];
        }
        self.big.clear();
        for (i, e) in self.entries.iter().enumerate() {
            if is_big(e) {
                self.big.push(i as u32);
            }
        }
    }
}

/// Index into LayerHash::parts.
const ROCKS: usize = 0;
const MOVING: usize = 1;

/// One collision layer's hash: the rocks, sorted only when they change, and the rest, sorted every tick. Entry indices
/// count through the rocks first.
pub struct LayerHash {
    ws: WorldSize,
    bw: i32,
    bh: i32,
    parts: [Part; 2],
}

impl LayerHash {
    pub fn new(ws: WorldSize) -> Self {
        let bw = ws.w as i32 / BUCKET;
        let bh = ws.h as i32 / BUCKET;
        let mut parts = [Part::default(), Part::default()];
        for p in parts.iter_mut() {
            p.finish(bw, bh);
        }
        Self { ws, bw, bh, parts }
    }

    /// Bucket indices that cover a clipped, non-empty rect.
    fn buckets(&self, r: TexRect) -> impl Iterator<Item = usize> + '_ {
        let bw = self.bw;
        ((r.y0 / BUCKET)..=((r.y1 - 1) / BUCKET))
            .flat_map(move |by| ((r.x0 / BUCKET)..=((r.x1 - 1) / BUCKET)).map(move |bx| (by * bw + bx) as usize))
    }

    /// Both parts, each with the index of its first entry.
    fn parts(&self) -> [(u32, &Part); 2] {
        [(0, &self.parts[ROCKS]), (self.parts[ROCKS].entries.len() as u32, &self.parts[MOVING])]
    }

    /// Entry indices whose CENTRE cell is inside the texel of level `lod` (the texel's cells).
    pub fn in_texel(&self, lod: Lod, texel: IVec2, out: &mut Vec<u32>) {
        out.clear();
        let r = lod.texel_rect(texel).clip(self.ws);
        if r.is_empty() {
            return;
        }
        for (first, p) in self.parts() {
            for b in self.buckets(r) {
                for i in p.start[b]..p.start[b + 1] {
                    let e = &p.entries[i as usize];
                    if r.contains(e.cx, e.cy) {
                        out.push(first + i);
                    }
                }
            }
        }
    }

    /// Every entity whose FOOTPRINT intersects rect. Clears out, then appends entry indices, each once.
    pub fn query_rect(&self, rect: TexRect, out: &mut Vec<u32>) {
        out.clear();
        // A small footprint has its centre within MARGIN of any cell it covers, so scanning rect.expand(MARGIN) finds
        // every small entity once.
        let scan = rect.expand(MARGIN).clip(self.ws);
        for (first, p) in self.parts() {
            if !scan.is_empty() {
                for b in self.buckets(scan) {
                    for i in p.start[b]..p.start[b + 1] {
                        let e = &p.entries[i as usize];
                        if !is_big(e) && e.fp.intersects(rect) {
                            out.push(first + i);
                        }
                    }
                }
            }
            out.extend(p.big.iter().filter(|&&i| p.entries[i as usize].fp.intersects(rect)).map(|&i| first + i));
        }
    }

    /// Entry by index, as returned by in_texel() and query_rect().
    pub fn entry(&self, i: u32) -> &HashEntry {
        let rocks = &self.parts[ROCKS].entries;
        rocks.get(i as usize).unwrap_or_else(|| &self.parts[MOVING].entries[i as usize - rocks.len()])
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.parts.iter().flat_map(|p| p.entries.iter().map(|e| e.entity))
    }

    pub fn len(&self) -> usize {
        self.parts.iter().map(|p| p.entries.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn push(&mut self, part: usize, entity: Entity, pos: Vec2, size: f32) {
        let c = clamp_to_world(centre_texel(pos), self.ws);
        let fp = footprint_from_centre(c, size).clip(self.ws);
        self.parts[part].entries.push(HashEntry { entity, cx: c.x, cy: c.y, fp });
    }
}

/// Position hash for the collision layers: [Ground, Crowd]. Grass is not hashed.
#[derive(Resource)]
pub struct PositionHash {
    pub layers: [LayerHash; 2],
}

/// Index into PositionHash::layers for a layer, or None for grass.
fn hash_index(l: Layer) -> Option<usize> {
    match l {
        Layer::Ground => Some(0),
        Layer::Crowd => Some(1),
        Layer::LowerGrass | Layer::HigherGrass => None,
    }
}

impl PositionHash {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerHash::new(ws), LayerHash::new(ws)],
        }
    }

    /// None for grass layers.
    pub fn layer(&self, l: Layer) -> Option<&LayerHash> {
        hash_index(l).map(|i| &self.layers[i])
    }
}

/// After the bake: sorts every entity that is not static into its layer. The rocks are sorted only when the static index
/// was rebuilt.
pub fn position_hash_system(
    mut hash: ResMut<PositionHash>,
    mut m: ResMut<MapsMetrics>,
    base: Res<StaticBase>,
    rocks: Query<(Entity, &Transform2), With<MapStatic>>,
    moving: Query<(Entity, &Transform2), Without<MapStatic>>,
    mut seen: Local<Option<u64>>,
) {
    let hash = &mut *hash;
    if *seen != Some(base.version) {
        *seen = Some(base.version);
        fill(hash, ROCKS, rocks.iter());
    }
    fill(hash, MOVING, moving.iter());
    m.hashed = [hash.layers[0].len() as u32, hash.layers[1].len() as u32];
}

fn fill<'a>(hash: &mut PositionHash, part: usize, items: impl Iterator<Item = (Entity, &'a Transform2)>) {
    for h in hash.layers.iter_mut() {
        h.parts[part].entries.clear();
    }
    for (e, t) in items {
        if let Some(i) = hash_index(t.layer) {
            hash.layers[i].push(part, e, t.pos, t.size);
        }
    }
    for h in hash.layers.iter_mut() {
        let (bw, bh) = (h.bw, h.bh);
        h.parts[part].finish(bw, bh);
    }
}
