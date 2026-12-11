use bevy_ecs::entity::Entity;
use bevy_ecs::resource::Resource;
use ln_core::{Layer, Vec2};

use crate::grid::{clamp_to_world, centre_texel, footprint_from_centre, TexRect, WorldSize, MARGIN, TILE};

/// Tile index ty * tiles_x + tx.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TileId(pub u16);

/// (tx, ty) of a clamped texel.
pub fn tile_of(c: ln_core::IVec2) -> (u32, u32) {
    ((c.x / TILE) as u32, (c.y / TILE) as u32)
}

pub fn tile_rect(ws: WorldSize, t: TileId) -> TexRect {
    let tx = (t.0 as u32 % ws.tiles_x()) as i32;
    let ty = (t.0 as u32 / ws.tiles_x()) as i32;
    TexRect {
        x0: tx * TILE,
        y0: ty * TILE,
        x1: tx * TILE + TILE,
        y1: ty * TILE + TILE,
    }
}

/// The tile grown by MARGIN on every side, clipped to the world.
pub fn write_window(ws: WorldSize, t: TileId) -> TexRect {
    tile_rect(ws, t).expand(MARGIN).clip(ws)
}

/// Tile (tx, ty) has phase (tx & 1) | ((ty & 1) << 1).
pub fn phase_of(t: TileId, ws: WorldSize) -> u8 {
    let tx = t.0 as u32 % ws.tiles_x();
    let ty = t.0 as u32 / ws.tiles_x();
    ((tx & 1) | ((ty & 1) << 1)) as u8
}

/// Calls f for every tile of `phase`, in row-major tile order.
pub fn for_phase(ws: WorldSize, phase: u8, mut f: impl FnMut(TileId)) {
    let (px, py) = ((phase & 1) as u32, (phase >> 1) as u32);
    for ty in (py..ws.tiles_y()).step_by(2) {
        for tx in (px..ws.tiles_x()).step_by(2) {
            f(TileId((ty * ws.tiles_x() + tx) as u16));
        }
    }
}

/// One entity to paint or add, with its footprints. P is the payload (colour, comfort value).
#[derive(Clone, Copy, Debug)]
pub struct BinItem<P: Copy> {
    pub entity: Entity,
    pub layer: Layer,
    /// Unclipped footprint.
    pub fp_raw: TexRect,
    /// Footprint clipped to the world.
    pub fp: TexRect,
    pub p: P,
}

/// Entities binned per tile by centre texel. Buffers are reused, so there is no allocation after warm-up.
pub struct TileBins<P: Copy> {
    items: Vec<BinItem<P>>,
    /// tiles + 1 offsets into items.
    start: Vec<u32>,
    /// Entities whose write would leave their owner's window. Painted serially before the phases.
    pub oversize: Vec<BinItem<P>>,
    scratch: Vec<(TileId, BinItem<P>)>,
    cursor: Vec<u32>,
    perm: Vec<u32>,
}

impl<P: Copy> Default for TileBins<P> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            start: Vec::new(),
            oversize: Vec::new(),
            scratch: Vec::new(),
            cursor: Vec::new(),
            perm: Vec::new(),
        }
    }
}

impl<P: Copy> TileBins<P> {
    /// ring = extra texels written around the footprint (0 for colour, 1 for comfort).
    /// An entity is binned only if its write (footprint + ring) stays inside its owner tile's window.
    pub fn rebuild(&mut self, ws: WorldSize, ring: i32, src: impl Iterator<Item = (Entity, Layer, Vec2, f32, P)>) {
        self.oversize.clear();
        self.scratch.clear();
        let tiles_x = ws.tiles_x();
        for (entity, layer, pos, size, p) in src {
            let c = clamp_to_world(centre_texel(pos), ws);
            let (tx, ty) = tile_of(c);
            let tile = TileId((ty * tiles_x + tx) as u16);
            let fp_raw = footprint_from_centre(c, size);
            let item = BinItem {
                entity,
                layer,
                fp_raw,
                fp: fp_raw.clip(ws),
                p,
            };
            if write_window(ws, tile).contains_rect(fp_raw.expand(ring).clip(ws)) {
                self.scratch.push((tile, item));
            } else {
                self.oversize.push(item);
            }
        }

        // Counting sort by tile: count, prefix sum, scatter.
        let tiles = ws.tiles();
        self.start.clear();
        self.start.resize(tiles + 1, 0);
        for (t, _) in &self.scratch {
            self.start[t.0 as usize + 1] += 1;
        }
        for i in 0..tiles {
            self.start[i + 1] += self.start[i];
        }
        self.cursor.clear();
        self.cursor.extend_from_slice(&self.start[..tiles]);
        self.perm.clear();
        self.perm.resize(self.scratch.len(), 0);
        for (i, (t, _)) in self.scratch.iter().enumerate() {
            let c = &mut self.cursor[t.0 as usize];
            self.perm[*c as usize] = i as u32;
            *c += 1;
        }
        self.items.clear();
        for &i in &self.perm {
            self.items.push(self.scratch[i as usize].1);
        }
    }

    pub fn tile(&self, t: TileId) -> &[BinItem<P>] {
        let s = self.start[t.0 as usize] as usize;
        let e = self.start[t.0 as usize + 1] as usize;
        &self.items[s..e]
    }

    /// Binned items, then the oversize list.
    pub fn all(&self) -> impl Iterator<Item = &BinItem<P>> {
        self.items.iter().chain(self.oversize.iter())
    }

    /// Binned plus oversize.
    pub fn len(&self) -> usize {
        self.items.len() + self.oversize.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Phased is the default. Plain exists for M4 and for debugging.
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FillMode {
    #[default]
    Phased,
    Plain,
}

/// Runs `write` for every entity. Phased: oversize first, serially, then the four phases,
/// each tile writing only inside its own window. Plain: one loop, no window rule.
pub fn run_fill<P: Copy>(
    ws: WorldSize,
    bins: &TileBins<P>,
    mode: FillMode,
    mut write: impl FnMut(&BinItem<P>, TileWriter),
) {
    match mode {
        FillMode::Plain => {
            for it in bins.all() {
                write(it, TileWriter::ANY);
            }
        }
        FillMode::Phased => {
            for it in &bins.oversize {
                write(it, TileWriter::ANY);
            }
            for phase in 0..4 {
                for_phase(ws, phase, |t| {
                    let w = TileWriter::owner(write_window(ws, t));
                    for it in bins.tile(t) {
                        write(it, w);
                    }
                });
            }
        }
    }
}

/// Debug guard: in debug builds every texel write calls check(x, y), which asserts the texel lies
/// inside the owner window. Zero cost in release.
#[derive(Clone, Copy)]
pub struct TileWriter {
    #[cfg(debug_assertions)]
    window: Option<TexRect>,
}

impl TileWriter {
    /// Writes with no window (oversize pass, plain mode, serial bakes).
    pub const ANY: Self = Self {
        #[cfg(debug_assertions)]
        window: None,
    };

    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    pub fn owner(window: TexRect) -> Self {
        Self {
            #[cfg(debug_assertions)]
            window: Some(window),
        }
    }

    #[inline]
    pub fn check(&self, x: i32, y: i32) {
        #[cfg(debug_assertions)]
        {
            if let Some(w) = self.window {
                assert!(w.contains(x, y), "texel ({x}, {y}) written outside its owner window {w:?}");
            }
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = (x, y);
        }
    }
}
