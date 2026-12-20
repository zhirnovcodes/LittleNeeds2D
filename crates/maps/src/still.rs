//! Still things: plants, and anything else that does not move and that the maps show (grass-layer entities, and food
//! that is MapStatic). StillIndex lists them by 64 x 64-cell chunk. Their part of the colour, comfort and food maps is
//! kept in StillMaps and redone only in a chunk where something changed, or that the camera brought to another level.
//! The per-tick fills add only the moving entities on top (Touched), and take them off again at the next fill.

use bevy_ecs::component::Component;
use bevy_ecs::entity::{Entity, EntityHashMap};
use bevy_ecs::lifecycle::Remove;
use bevy_ecs::observer::On;
use bevy_ecs::prelude::{Changed, Has, Or, Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::{IVec2, Layer, Lod, Render, TexRect, Transform2, WorldSize};
use lod::{LodState, LodTex, LodValue, Reduce};

use crate::color_map::{ColourHide, ColourPasses, GrassHide};
use crate::comfort::ComfortSource;
use crate::cover::TexelCover;
use crate::grid::{centre_texel, clamp_to_world, footprint_from_centre};
use crate::nutrition::Edible;
use crate::presence::Presence32;
use crate::rocks::RockColour;
use crate::shape::BlobShape;
use crate::statics::{MapStatic, RasterJobs, StaticBase, StaticIndex};

/// A chunk's colour or comfort changed.
pub const LOOK: u8 = 1;
/// A chunk's food changed.
pub const FOOD: u8 = 2;

/// One still thing, as the index last saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StillEntry {
    pub entity: Entity,
    pub layer: Layer,
    /// Unclipped footprint.
    pub fp_raw: TexRect,
    /// Footprint clipped to the world.
    pub fp: TexRect,
    /// The chunk of its centre: every entry has exactly one.
    pub home: u32,
    pub bucket: Option<u8>,
    pub hide: Option<f32>,
    pub cover: Option<TexelCover>,
    pub shape: Option<BlobShape>,
    pub comfort: f32,
    pub food: f32,
}

impl StillEntry {
    /// What has to be redone in the chunks of two states of one entity.
    fn diff(&self, o: &Self) -> u8 {
        if self.layer != o.layer || self.fp_raw != o.fp_raw {
            return LOOK | FOOD;
        }
        let look = self.bucket != o.bucket
            || self.hide != o.hide
            || self.cover != o.cover
            || self.shape != o.shape
            || self.comfort != o.comfort;
        (if look { LOOK } else { 0 }) | (if self.food != o.food { FOOD } else { 0 })
    }
}

/// The still things by chunk.
#[derive(Resource)]
pub struct StillIndex {
    ws: WorldSize,
    chunk: i32,
    cw: i32,
    slots: Vec<StillEntry>,
    free: Vec<u32>,
    by_entity: EntityHashMap<u32>,
    /// Slots whose footprint (with its 1-cell comfort ring) touches the chunk.
    lists: Vec<Vec<u32>>,
    /// LOOK | FOOD per chunk, and the chunks that have any.
    dirty: Vec<u8>,
    dirty_list: Vec<u32>,
    removed: Vec<Entity>,
    /// +1 whenever something a picture shows changed.
    pub look_version: u64,
}

impl StillIndex {
    pub fn new(ws: WorldSize, chunk: u32) -> Self {
        let chunk = chunk as i32;
        let (cw, ch) = ((ws.w as i32 + chunk - 1) / chunk, (ws.h as i32 + chunk - 1) / chunk);
        let n = (cw * ch) as usize;
        Self {
            ws,
            chunk,
            cw,
            slots: Vec::new(),
            free: Vec::new(),
            by_entity: EntityHashMap::default(),
            lists: vec![Vec::new(); n],
            dirty: vec![0; n],
            dirty_list: Vec::new(),
            removed: Vec::new(),
            look_version: 0,
        }
    }

    /// Number of chunks.
    pub fn chunks(&self) -> u32 {
        self.lists.len() as u32
    }

    /// Number of still things.
    pub fn len(&self) -> usize {
        self.by_entity.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_entity.is_empty()
    }

    /// Cells of a chunk, clipped to the world.
    pub fn rect(&self, c: u32) -> TexRect {
        let (x, y) = (c as i32 % self.cw * self.chunk, c as i32 / self.cw * self.chunk);
        TexRect { x0: x, y0: y, x1: x + self.chunk, y1: y + self.chunk }.clip(self.ws)
    }

    /// The chunk of a cell inside the world.
    pub fn chunk_of(&self, cell: IVec2) -> u32 {
        (cell.y / self.chunk * self.cw + cell.x / self.chunk) as u32
    }

    /// The chunks a rect touches.
    pub fn chunks_in(&self, r: TexRect) -> impl Iterator<Item = u32> + use<> {
        let (cw, k) = (self.cw, self.chunk);
        let r = r.clip(self.ws);
        let (xs, ys) = if r.is_empty() {
            (0..0, 0..0)
        } else {
            (r.x0 / k..(r.x1 - 1) / k + 1, r.y0 / k..(r.y1 - 1) / k + 1)
        };
        ys.flat_map(move |y| xs.clone().map(move |x| (y * cw + x) as u32))
    }

    /// Every entry that touches the chunk (footprint plus a 1-cell ring).
    pub fn touching(&self, c: u32) -> impl Iterator<Item = &StillEntry> {
        self.lists[c as usize].iter().map(|&s| &self.slots[s as usize])
    }

    /// The entries whose centre is in the chunk: over all chunks, each entry once.
    pub fn at_home(&self, c: u32) -> impl Iterator<Item = &StillEntry> {
        self.touching(c).filter(move |e| e.home == c)
    }

    /// True if an entry on a grass layer covers a cell of the rect.
    pub fn grass_in(&self, r: TexRect) -> bool {
        self.chunks_in(r).any(|c| self.touching(c).any(|e| e.layer.is_grass() && e.fp.intersects(r)))
    }

    fn mark(&mut self, c: u32, what: u8) {
        let d = &mut self.dirty[c as usize];
        if *d == 0 {
            self.dirty_list.push(c);
        }
        *d |= what;
    }

    fn mark_entry(&mut self, e: &StillEntry, what: u8) {
        if what & LOOK != 0 {
            self.look_version += 1;
        }
        for c in self.chunks_in(e.fp_raw.expand(1)) {
            self.mark(c, what);
        }
    }

    fn unlist(&mut self, slot: u32) {
        for c in self.chunks_in(self.slots[slot as usize].fp_raw.expand(1)) {
            let l = &mut self.lists[c as usize];
            if let Some(i) = l.iter().position(|&s| s == slot) {
                l.swap_remove(i);
            }
        }
    }

    fn list(&mut self, slot: u32) {
        for c in self.chunks_in(self.slots[slot as usize].fp_raw.expand(1)) {
            self.lists[c as usize].push(slot);
        }
    }

    fn remove(&mut self, entity: Entity) {
        if let Some(slot) = self.by_entity.remove(&entity) {
            let e = self.slots[slot as usize];
            self.mark_entry(&e, LOOK | FOOD);
            self.unlist(slot);
            self.free.push(slot);
        }
    }

    fn put(&mut self, e: StillEntry) {
        let Some(slot) = self.by_entity.get(&e.entity).copied() else {
            let slot = match self.free.pop() {
                Some(s) => {
                    self.slots[s as usize] = e;
                    s
                }
                None => {
                    self.slots.push(e);
                    self.slots.len() as u32 - 1
                }
            };
            self.by_entity.insert(e.entity, slot);
            self.list(slot);
            self.mark_entry(&e, LOOK | FOOD);
            return;
        };
        let old = self.slots[slot as usize];
        let what = old.diff(&e);
        if what == 0 {
            return;
        }
        self.mark_entry(&old, what);
        if old.fp_raw == e.fp_raw {
            self.slots[slot as usize] = e;
        } else {
            self.unlist(slot);
            self.slots[slot as usize] = e;
            self.list(slot);
            self.mark_entry(&e, what);
        }
    }

    /// Takes what changed: (chunk, LOOK | FOOD).
    fn take_dirty(&mut self) -> Vec<(u32, u8)> {
        let Self { dirty, dirty_list, .. } = self;
        dirty_list.drain(..).map(|c| (c, std::mem::take(&mut dirty[c as usize]))).collect()
    }
}

/// Observer: a component the index depends on is gone (a despawn included), so the entity is looked at again. Removal
/// messages live for two frames only and a frame may run no tick, so the index keeps its own list.
pub fn on_still_removed<C: Component>(on: On<Remove<C>>, mut index: ResMut<StillIndex>) {
    if index.by_entity.contains_key(&on.entity) {
        index.removed.push(on.entity);
    }
}

/// Observer: a rock went away. Grass that goes away is not the static index's business.
pub fn on_static_removed(on: On<Remove<MapStatic>>, t: Query<&Transform2>, mut index: ResMut<StaticIndex>) {
    if t.get(on.entity).map_or(true, |t| !t.layer.is_grass()) {
        index.removed = true;
    }
}

type StillData<'a> = (
    Entity,
    &'a Transform2,
    Option<&'a Render>,
    Option<&'a Edible>,
    Option<&'a ComfortSource>,
    Option<&'a TexelCover>,
    Option<&'a BlobShape>,
    Option<&'a ColourHide>,
    Has<MapStatic>,
);

type StillItem<'a> = (
    Entity,
    &'a Transform2,
    Option<&'a Render>,
    Option<&'a Edible>,
    Option<&'a ComfortSource>,
    Option<&'a TexelCover>,
    Option<&'a BlobShape>,
    Option<&'a ColourHide>,
    bool,
);

type StillChanged = Or<(
    Changed<Transform2>,
    Changed<Render>,
    Changed<Edible>,
    Changed<ComfortSource>,
    Changed<TexelCover>,
    Changed<BlobShape>,
    Changed<ColourHide>,
    Changed<MapStatic>,
)>;

/// The index entry of an entity, or None when it is not a still thing.
fn entry(index: &StillIndex, (entity, t, r, food, comfort, cover, shape, hide, is_static): StillItem) -> Option<StillEntry> {
    if !(t.layer.is_grass() || (is_static && food.is_some())) {
        return None;
    }
    let c = clamp_to_world(centre_texel(t.pos), index.ws);
    let fp_raw = footprint_from_centre(c, t.size);
    Some(StillEntry {
        entity,
        layer: t.layer,
        fp_raw,
        fp: fp_raw.clip(index.ws),
        home: index.chunk_of(c),
        bucket: r.map(|r| r.bucket()),
        hide: hide.map(|h| h.0),
        cover: cover.copied(),
        shape: shape.copied(),
        comfort: comfort.map_or(0.0, |c| c.0),
        food: food.map_or(0.0, |f| f.nutrition),
    })
}

/// Every tick, in MapsSet::Bake: brings the index up to date with what changed since the last run.
pub fn still_index_system(
    st: Res<LodState>,
    mut index: ResMut<StillIndex>,
    changed: Query<StillData, StillChanged>,
    all: Query<StillData>,
) {
    let index = &mut *index;
    if index.chunk != st.chunk as i32 {
        // Another chunk size: start again from every entity.
        let version = index.look_version + 1;
        *index = StillIndex::new(index.ws, st.chunk);
        index.look_version = version;
        for d in &all {
            if let Some(e) = entry(index, d) {
                index.put(e);
            }
        }
        return;
    }
    for id in std::mem::take(&mut index.removed) {
        match all.get(id).ok().and_then(|d| entry(index, d)) {
            Some(e) => index.put(e),
            None => index.remove(id),
        }
    }
    for d in &changed {
        let id = d.0;
        match entry(index, d) {
            Some(e) => index.put(e),
            None => index.remove(id),
        }
    }
}

/// The texels of one map that hold something moving, per level.
#[derive(Default)]
pub struct Touched {
    bits: [Vec<u64>; 4],
    list: [Vec<IVec2>; 4],
}

impl Touched {
    /// Marks a texel. True the first time.
    pub fn mark<T: LodValue>(&mut self, tex: &LodTex<T>, k: Lod, t: IVec2) -> bool {
        let i = tex.idx(k, t);
        let bits = &mut self.bits[k.0 as usize];
        if bits.len() * 64 <= i {
            bits.resize(tex.level(k).len().div_ceil(64), 0);
        }
        let bit = 1u64 << (i % 64);
        if bits[i / 64] & bit != 0 {
            return false;
        }
        bits[i / 64] |= bit;
        self.list[k.0 as usize].push(t);
        true
    }

    /// The touched texels of a level.
    pub fn at(&self, k: Lod) -> &[IVec2] {
        &self.list[k.0 as usize]
    }

    /// Puts the still value back in every touched texel, and forgets them.
    pub fn undo<T: LodValue>(&mut self, map: &mut LodTex<T>, still: &LodTex<T>) {
        for k in Lod::ALL {
            let (bits, list) = (&mut self.bits[k.0 as usize], &mut self.list[k.0 as usize]);
            for t in list.drain(..) {
                let i = map.idx(k, t);
                bits[i / 64] &= !(1u64 << (i % 64));
                map.level_mut(k)[i] = still.level(k)[i];
            }
        }
    }

    /// Redoes the coarser levels above the touched texels from their four finer texels. Zones are whole chunks, so a
    /// texel with one finer child has all four.
    pub fn raise<T: LodValue>(&mut self, map: &mut LodTex<T>, st: &LodState, r: Reduce) {
        if !st.enabled {
            return;
        }
        for k in [Lod::L3, Lod::L2, Lod::L1] {
            let up = Lod(k.0 - 1);
            for i in 0..self.list[k.0 as usize].len() {
                let t = self.list[k.0 as usize][i] >> 1;
                if self.mark(map, up, t) {
                    *map.texel_mut(up, t) = from_children(map, k, t, r);
                }
            }
        }
    }
}

/// The value of texel `t` of the level below `k`, from its four texels of level `k`.
fn from_children<T: LodValue>(map: &LodTex<T>, k: Lod, t: IVec2, r: Reduce) -> T {
    let c = t * 2;
    T::reduce(r, [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE].map(|d| *map.texel_ref(k, c + d)))
}

/// The still part of the maps on every level, and which texels of the maps hold something moving.
/// Index 0 is the Lower group, 1 the Higher group.
#[derive(Resource)]
pub struct StillMaps {
    /// Share of a moving thing's colour that still shows (grass cuts it, rock hides it). Only at each cell's hi level.
    pub keep: [LodTex<f32>; 2],
    /// Colour of the grass and rocks.
    pub colour: [LodTex<Presence32>; 2],
    /// Comfort of the statics and the grass.
    pub comfort: [LodTex<f32>; 2],
    /// Food that does not move.
    pub food: [LodTex<f32>; 2],
    pub touched_colour: [Touched; 2],
    pub touched_comfort: [Touched; 2],
    pub touched_food: [Touched; 2],
    /// Per chunk, its hi level + 1 when it was last built; 0 = never.
    built: Vec<u8>,
    /// Chunks to redo this tick: (chunk, LOOK | FOOD).
    pub todo: Vec<(u32, u8)>,
}

impl StillMaps {
    pub fn new(st: &LodState) -> Self {
        let zero = || [LodTex::new(st, 0.0f32), LodTex::new(st, 0.0)];
        Self {
            keep: [LodTex::new(st, 1.0), LodTex::new(st, 1.0)],
            colour: [LodTex::new(st, Presence32::default()), LodTex::new(st, Presence32::default())],
            comfort: zero(),
            food: zero(),
            touched_colour: Default::default(),
            touched_comfort: Default::default(),
            touched_food: Default::default(),
            built: Vec::new(),
            todo: Vec::new(),
        }
    }
}

/// Last in MapsSet::Bake: lists the chunks to redo this tick: those with a changed still thing, those whose finest level
/// changed (the camera moved), and all of them after a change of the rocks or the colour settings.
pub fn still_todo_system(
    st: Res<LodState>,
    base: Res<StaticBase>,
    jobs: Res<RasterJobs>,
    looks: (Res<GrassHide>, Res<RockColour>, Res<ColourPasses>),
    mut index: ResMut<StillIndex>,
    mut maps: ResMut<StillMaps>,
    mut last: Local<Option<(GrassHide, RockColour, ColourPasses, u64)>>,
) {
    if Lod::ALL.iter().any(|&k| maps.keep[0].side(k) != st.texels(k)) {
        *maps = StillMaps::new(&st);
    }
    let maps = &mut *maps;
    let now = (*looks.0, *looks.1, *looks.2, base.version);
    if *last != Some(now) || maps.built.len() != index.chunks() as usize {
        *last = Some(now);
        maps.built.clear();
        maps.built.resize(index.chunks() as usize, 0);
    }
    for (_, r) in &jobs.0 {
        for c in index.chunks_in(*r) {
            index.mark(c, LOOK);
        }
    }
    for c in 0..index.chunks() {
        let r = index.rect(c);
        let hi = st.hi_at(IVec2::new(r.x0, r.y0)).0 + 1;
        if maps.built[c as usize] != hi {
            maps.built[c as usize] = hi;
            index.mark(c, LOOK | FOOD);
        }
    }
    maps.todo = index.take_dirty();
}

/// Run condition: some chunk's colour or comfort is redone this tick.
pub fn still_look_changed(maps: Res<StillMaps>) -> bool {
    maps.todo.iter().any(|(_, w)| w & LOOK != 0)
}

/// The part of `a` inside `b`.
pub fn cut(a: TexRect, b: TexRect) -> TexRect {
    TexRect { x0: a.x0.max(b.x0), y0: a.y0.max(b.y0), x1: a.x1.min(b.x1), y1: a.y1.min(b.y1) }
}

/// Calls f(texel, sum of weight over its cells in the region) for every texel of level k that the region touches. The
/// region lies inside one chunk whose hi level is k.
pub fn for_texels(k: Lod, region: TexRect, weight: impl Fn(i32, i32) -> f32, mut f: impl FnMut(IVec2, f32)) {
    if region.is_empty() {
        return;
    }
    for (tx, ty) in texels_of(k, region).cells() {
        let t = IVec2::new(tx, ty);
        f(t, cut(k.texel_rect(t), region).cells().map(|(x, y)| weight(x, y)).sum());
    }
}

/// Every texel of level k that a rect of cells touches.
pub fn texels_of(k: Lod, rect: TexRect) -> TexRect {
    let n = k.cells_per_texel() as i32;
    TexRect { x0: rect.x0 / n, y0: rect.y0 / n, x1: (rect.x1 + n - 1) / n, y1: (rect.y1 + n - 1) / n }
}

/// Builds the coarser levels of a chunk from its hi level, then copies all of them to the map the readers use.
pub fn finish_chunk<T: LodValue>(still: &mut LodTex<T>, map: &mut LodTex<T>, st: &LodState, rect: TexRect, hi: Lod, r: Reduce) {
    let lowest = if st.enabled { 0 } else { hi.0 };
    for k in (lowest..hi.0).rev() {
        for (x, y) in texels_of(Lod(k), rect).cells() {
            let t = IVec2::new(x, y);
            *still.texel_mut(Lod(k), t) = from_children(still, Lod(k + 1), t, r);
        }
    }
    for k in (lowest..=hi.0).map(Lod) {
        for (x, y) in texels_of(k, rect).cells() {
            let t = IVec2::new(x, y);
            *map.texel_mut(k, t) = *still.texel_ref(k, t);
        }
    }
}
