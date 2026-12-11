use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, ResMut};
use bevy_ecs::resource::Resource;
use ln_core::{Layer, Transform2, Vec2};

use crate::grid::{centre_texel, clamp_to_world, footprint_from_centre, TexRect, WorldSize, MARGIN};
use crate::plugin::MapsMetrics;

/// One entity in the hash: its centre texel and its clipped footprint.
#[derive(Clone, Copy, Debug)]
pub struct HashEntry {
    pub entity: Entity,
    pub cx: u16,
    pub cy: u16,
    pub fp: TexRect,
}

/// Cells per tile.
const CELLS: usize = 256;

/// True when the footprint reaches more than MARGIN past the centre. Such entries get a linear scan.
fn is_big(e: &HashEntry) -> bool {
    let (cx, cy) = (e.cx as i32, e.cy as i32);
    let far = (cx - e.fp.x0).max(e.fp.x1 - 1 - cx).max(cy - e.fp.y0).max(e.fp.y1 - 1 - cy);
    far > MARGIN
}

/// Tile-major cell index inside a tile: local (y & 15) * 16 + (x & 15).
fn local_cell(cx: u16, cy: u16) -> usize {
    ((cy & 15) * 16 + (cx & 15)) as usize
}

/// Position hash for one collision layer. Entities are keyed by centre texel; cells are numbered tile-major,
/// so each tile owns one contiguous range of `off` and `slots`.
pub struct LayerHash {
    ws: WorldSize,
    entries: Vec<HashEntry>,
    /// Entry indices grouped by tile-major cell.
    slots: Vec<u32>,
    /// One start per cell plus a sentinel (tiles * 256 + 1).
    off: Vec<u32>,
    /// Entries whose footprint reaches more than MARGIN from the centre.
    big: Vec<u32>,
    tile_start: Vec<u32>,
    cursor: Vec<u32>,
    order: Vec<u32>,
}

impl LayerHash {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            ws,
            entries: Vec::new(),
            slots: Vec::new(),
            off: Vec::new(),
            big: Vec::new(),
            tile_start: Vec::new(),
            cursor: Vec::new(),
            order: Vec::new(),
        }
    }

    fn key(&self, x: u32, y: u32) -> usize {
        let tiles_x = self.ws.tiles_x();
        let tile = (y >> 4) * tiles_x + (x >> 4);
        tile as usize * CELLS + ((y & 15) * 16 + (x & 15)) as usize
    }

    /// Entry indices whose CENTRE texel is (x, y).
    pub fn cell(&self, x: u32, y: u32) -> &[u32] {
        let k = self.key(x, y);
        &self.slots[self.off[k] as usize..self.off[k + 1] as usize]
    }

    /// Entry by index, as returned by cell() and query_rect().
    pub fn entry(&self, i: u32) -> &HashEntry {
        &self.entries[i as usize]
    }

    /// Start offsets, one per cell plus a sentinel. Non-decreasing.
    pub fn offsets(&self) -> &[u32] {
        &self.off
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

    /// Every entity whose FOOTPRINT intersects rect. Clears out, then appends entry indices, each once.
    pub fn query_rect(&self, rect: TexRect, out: &mut Vec<u32>) {
        out.clear();
        // A small footprint has its centre within MARGIN of any texel it covers, so scanning
        // rect.expand(MARGIN) finds every small entity once.
        for (x, y) in rect.expand(MARGIN).clip(self.ws).cells() {
            for &i in self.cell(x as u32, y as u32) {
                let e = &self.entries[i as usize];
                if !is_big(e) && e.fp.intersects(rect) {
                    out.push(i);
                }
            }
        }
        for &i in &self.big {
            if self.entries[i as usize].fp.intersects(rect) {
                out.push(i);
            }
        }
    }

    fn begin(&mut self) {
        self.entries.clear();
    }

    fn push(&mut self, entity: Entity, pos: Vec2, size: f32) {
        let c = clamp_to_world(centre_texel(pos), self.ws);
        let fp = footprint_from_centre(c, size).clip(self.ws);
        self.entries.push(HashEntry {
            entity,
            cx: c.x as u16,
            cy: c.y as u16,
            fp,
        });
    }

    /// Bin by tile, then counting-sort each tile by local cell, then mark the big entries.
    fn finish(&mut self) {
        let ws = self.ws;
        let tiles = ws.tiles();
        let tiles_x = ws.tiles_x();
        let n = self.entries.len();
        let tile_of = |e: &HashEntry| ((e.cy as u32 >> 4) * tiles_x + (e.cx as u32 >> 4)) as usize;

        // 1. Bin entry indices by tile.
        self.tile_start.clear();
        self.tile_start.resize(tiles + 1, 0);
        for e in &self.entries {
            self.tile_start[tile_of(e) + 1] += 1;
        }
        for t in 0..tiles {
            self.tile_start[t + 1] += self.tile_start[t];
        }
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.tile_start[..tiles]);
        self.order.clear();
        self.order.resize(n, 0);
        for (i, e) in self.entries.iter().enumerate() {
            let c = &mut self.cursor[tile_of(e)];
            self.order[*c as usize] = i as u32;
            *c += 1;
        }

        // 2. Per tile, counting sort by local cell. Each tile writes only its own ranges.
        self.slots.clear();
        self.slots.resize(n, 0);
        self.off.clear();
        self.off.resize(tiles * CELLS + 1, 0);
        for t in 0..tiles {
            let s = self.tile_start[t] as usize;
            let end = self.tile_start[t + 1] as usize;
            let mut next = [0u32; CELLS];
            for &i in &self.order[s..end] {
                let e = &self.entries[i as usize];
                next[local_cell(e.cx, e.cy)] += 1;
            }
            let mut acc = s as u32;
            for k in 0..CELLS {
                self.off[t * CELLS + k] = acc;
                let c = next[k];
                next[k] = acc;
                acc += c;
            }
            for &i in &self.order[s..end] {
                let e = &self.entries[i as usize];
                let c = &mut next[local_cell(e.cx, e.cy)];
                self.slots[*c as usize] = i;
                *c += 1;
            }
        }
        self.off[tiles * CELLS] = n as u32;

        // 3. Big entries.
        self.big.clear();
        for (i, e) in self.entries.iter().enumerate() {
            if is_big(e) {
                self.big.push(i as u32);
            }
        }
    }
}

/// Position hash for the collision layers: [Ground, Crowd]. Grass is not hashed (D4).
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
pub fn position_hash_system(
    mut hash: ResMut<PositionHash>,
    mut m: ResMut<MapsMetrics>,
    q: Query<(Entity, &Transform2)>,
) {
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
