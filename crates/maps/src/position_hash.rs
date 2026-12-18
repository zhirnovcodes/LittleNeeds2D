//! Position hash: one sorted list per collision layer over the whole world, keyed by 8 x 8-cell bucket. Entities are
//! keyed by their centre cell. Nothing is capped or lost: a footprint that reaches far from its centre (more than
//! MARGIN) goes in a short list that every query scans.

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, ResMut};
use bevy_ecs::resource::Resource;
use ln_core::IVec2;
use ln_core::{Layer, Lod, TexRect, Transform2, Vec2, WorldSize};

use crate::grid::{centre_texel, clamp_to_world, footprint_from_centre, MARGIN};
use crate::plugin::MapsMetrics;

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

/// One collision layer's hash.
pub struct LayerHash {
    ws: WorldSize,
    bw: i32,
    bh: i32,
    /// Sorted by bucket (row-major over the buckets).
    entries: Vec<HashEntry>,
    /// One start per bucket plus a sentinel.
    start: Vec<u32>,
    /// Entries whose footprint reaches more than MARGIN from the centre.
    big: Vec<u32>,
}

impl LayerHash {
    pub fn new(ws: WorldSize) -> Self {
        let bw = ws.w as i32 / BUCKET;
        let bh = ws.h as i32 / BUCKET;
        Self {
            ws,
            bw,
            bh,
            entries: Vec::new(),
            start: vec![0; (bw * bh) as usize + 1],
            big: Vec::new(),
        }
    }

    /// Bucket indices that cover a clipped, non-empty rect.
    fn buckets(&self, r: TexRect) -> impl Iterator<Item = usize> + '_ {
        let bw = self.bw;
        ((r.y0 / BUCKET)..=((r.y1 - 1) / BUCKET))
            .flat_map(move |by| ((r.x0 / BUCKET)..=((r.x1 - 1) / BUCKET)).map(move |bx| (by * bw + bx) as usize))
    }

    /// Entry indices whose CENTRE cell is inside the texel of level `lod` (the texel's cells).
    pub fn in_texel(&self, lod: Lod, texel: IVec2, out: &mut Vec<u32>) {
        out.clear();
        let r = lod.texel_rect(texel).clip(self.ws);
        if r.is_empty() {
            return;
        }
        for b in self.buckets(r) {
            for i in self.start[b]..self.start[b + 1] {
                let e = &self.entries[i as usize];
                if r.contains(e.cx, e.cy) {
                    out.push(i);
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
        if !scan.is_empty() {
            for b in self.buckets(scan) {
                for i in self.start[b]..self.start[b + 1] {
                    let e = &self.entries[i as usize];
                    if !is_big(e) && e.fp.intersects(rect) {
                        out.push(i);
                    }
                }
            }
        }
        for &i in &self.big {
            if self.entries[i as usize].fp.intersects(rect) {
                out.push(i);
            }
        }
    }

    /// Entry by index, as returned by in_texel() and query_rect().
    pub fn entry(&self, i: u32) -> &HashEntry {
        &self.entries[i as usize]
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entries.iter().map(|e| e.entity)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn begin(&mut self) {
        self.entries.clear();
    }

    fn push(&mut self, entity: Entity, pos: Vec2, size: f32) {
        let c = clamp_to_world(centre_texel(pos), self.ws);
        let fp = footprint_from_centre(c, size).clip(self.ws);
        self.entries.push(HashEntry { entity, cx: c.x, cy: c.y, fp });
    }

    /// Sorts the list by bucket, fills the bucket starts and marks the big entries.
    fn finish(&mut self) {
        let bw = self.bw;
        let bucket_of = |e: &HashEntry| ((e.cy / BUCKET) * bw + e.cx / BUCKET) as usize;
        self.entries.sort_unstable_by_key(|e| bucket_of(e));
        let nb = (self.bw * self.bh) as usize;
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

/// First per-tick work in Physics: rebuild both layers from every entity with a Transform2, statics included.
pub fn position_hash_system(mut hash: ResMut<PositionHash>, mut m: ResMut<MapsMetrics>, q: Query<(Entity, &Transform2)>) {
    for h in hash.layers.iter_mut() {
        h.begin();
    }
    for (e, t) in &q {
        if let Some(i) = hash_index(t.layer) {
            hash.layers[i].push(e, t.pos, t.size);
        }
    }
    for h in hash.layers.iter_mut() {
        h.finish();
    }
    m.hashed = [hash.layers[0].len() as u32, hash.layers[1].len() as u32];
}

