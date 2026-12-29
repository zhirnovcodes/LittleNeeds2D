//! Bites and food, on the bite map. A bite is stamped once (one writer, at each cell's hi level); every creature
//! and every food then applies what landed on its own footprint to itself. No entity lookups, no writes to others.

use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageWriter};
use bevy_ecs::change_detection::Mut;
use bevy_ecs::prelude::{Changed, Commands, Local, Query, Res, ResMut, With, Without};
use bevy_ecs::resource::Resource;
use bevy_platform::time::Instant;
use bevy_utils::Parallel;
use ln_core::{IVec2, Layer, Lod, Transform2, Vec2};
use lod::{LodState, LodTex};
use maps::write::for_hi_texels;
use maps::{collision_of, footprint, CollisionLayer, Edible, MapStatic, NutritionMap, StillIndex, TexRect, WorldSize};
use stats::{Dead, StatKind, Stats};

use crate::chain::ActionChain;
use crate::plugin::ActionsMetrics;

/// One bite: a square of `size` cells per side centred on `cell`, on one collision layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bite {
    pub cell: IVec2,
    pub layer: CollisionLayer,
    /// Cells per side (odd).
    pub size: u8,
    /// Most food the bite takes (ActionRates.bite_power), spread over the square.
    pub power: f32,
    /// Health a body loses when it lies wholly in a texel of the square: power x hit_factor for an Attack, 0 for Eat (A-D2).
    pub hurt: f32,
}

impl Bite {
    /// The unclipped square.
    pub fn square(&self) -> TexRect {
        let n = self.size.max(1) as i32;
        let s = (n - 1) / 2;
        let x0 = self.cell.x - s;
        let y0 = self.cell.y - s;
        TexRect { x0, y0, x1: x0 + n, y1: y0 + n }
    }

    /// The square clipped to the world.
    pub fn rect(&self, ws: WorldSize) -> TexRect {
        self.square().clip(ws)
    }

    /// Cells in the nominal square; the bite's want is power spread over this.
    pub fn area(&self) -> f32 {
        let n = self.size.max(1) as f32;
        n * n
    }
}

/// How hard a bite hits a target (A-D1). p: presence (0..=15) of the target's colour in its hi texel; n2: cells in that
/// texel; size: the bite's side. m is the cells of that colour, the bite covers a cells; the hit is the cover, then the
/// bite shared over those cells. Callers pass p = 15 for a target without a colour (m = n2). p = 0 gives 0.
pub fn hit_factor(p: u8, n2: u32, size: u8) -> f32 {
    if p == 0 {
        return 0.0;
    }
    let m = p as f32 / 15.0 * n2 as f32;
    let a = (size.max(1) as f32).powi(2);
    m.min(1.0).min(a / m)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind {
    /// Sim spawns Poop on Ground at pos.
    Poop,
    /// dna spawns a sample of the parent's DNA at pos on layer (sprayed by a male).
    Dna,
}

/// Sent by the run loop at the end of the tick. Sim spawns the entity (Poop on Ground at pos).
#[derive(Message, Clone, Copy, Debug)]
pub struct SpawnRequest {
    pub kind: SpawnKind,
    pub parent: Entity,
    pub pos: Vec2,
    pub layer: Layer,
}

/// Per collision layer and level: hurt is the sum of the hurt of the bites covering a texel; want is the food asked
/// for from it, in total. Both are written at each cell's hi level only (A-D3). dirty lists the texels stamped this
/// tick, so the next stamp clears exactly those.
#[derive(Resource)]
pub struct BiteMap {
    pub hurt: [LodTex<f32>; 2],
    pub want: [LodTex<f32>; 2],
    pub dirty: Vec<(CollisionLayer, Lod, IVec2)>,
    /// Some bite stamped this tick has hurt > 0; when false every hurt texel is 0 and the damage pass can be skipped.
    pub any_hurt: bool,
}

impl BiteMap {
    pub fn new(st: &LodState) -> Self {
        Self {
            hurt: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
            want: [LodTex::new(st, 0.0), LodTex::new(st, 0.0)],
            dirty: Vec::new(),
            any_hurt: false,
        }
    }
}

/// Bites and spawn requests gathered per thread by the run loop, drained by the stamp and send systems.
#[derive(Resource, Default)]
pub struct Gathered {
    pub bites: Parallel<Vec<Bite>>,
    pub spawns: Parallel<Vec<SpawnRequest>>,
}

/// Texels two rectangles share.
pub fn overlap_texels(a: TexRect, b: TexRect) -> u32 {
    let w = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0);
    let h = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0);
    (w * h) as u32
}

/// Food one texel gives to a bite: min(food there, food asked).
pub fn taken(nutrition: f32, want: f32) -> f32 {
    nutrition.min(want).max(0.0)
}

/// Runs first in ActionSet::Attach. A texture is reallocated when its sizes differ from the LOD state (the textures
/// start empty, as in maps) or when the state's generation changed. A reallocated texture is zero, so the dirty list
/// refers to nothing and is cleared.
pub fn bite_ensure_system(st: Res<LodState>, mut map: ResMut<BiteMap>) {
    let map: &mut BiteMap = &mut map;
    let mut realloc = false;
    for t in map.hurt.iter_mut().chain(map.want.iter_mut()) {
        if Lod::ALL.iter().any(|&l| t.side(l) != st.texels(l)) {
            *t = LodTex::new(&st, 0.0);
            realloc = true;
        } else {
            realloc |= t.ensure(&st);
        }
    }
    if realloc {
        map.dirty.clear();
    }
}

/// Single thread: clear last tick's stamped texels, then stamp this tick's bites. Each bite adds its hurt in full to
/// every texel it touches, and its power / size² per cell to the want of each texel.
pub fn stamp_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    mut map: ResMut<BiteMap>,
    mut gathered: ResMut<Gathered>,
    mut m: ResMut<ActionsMetrics>,
) {
    let t0 = Instant::now();
    let ws = *ws;
    let st: &LodState = &st;
    let map: &mut BiteMap = &mut map;
    for (cl, lod, t) in map.dirty.drain(..) {
        let c = cl as usize;
        *map.hurt[c].texel_mut(lod, t) = 0.0;
        *map.want[c].texel_mut(lod, t) = 0.0;
    }
    map.any_hurt = false;
    let mut count = 0u32;
    let mut per_level = [0u32; 4];
    for buf in gathered.bites.iter_mut() {
        for b in buf.drain(..) {
            let c = b.layer as usize;
            map.any_hurt |= b.hurt > 0.0;
            let per = b.power / b.area();
            per_level[st.hi_at(b.cell).0 as usize] += 1;
            for_hi_texels(st, b.rect(ws), |_: IVec2| 1.0, |k, t, cells, _| {
                *map.hurt[c].texel_mut(k, t) += b.hurt;
                *map.want[c].texel_mut(k, t) += per * cells;
                map.dirty.push((b.layer, k, t));
            });
            count += 1;
        }
    }
    m.bites += count;
    for k in 0..4 {
        m.bites_per_level[k] += per_level[k];
    }
    let mut bytes = [0usize; 4];
    for t in map.hurt.iter().chain(map.want.iter()) {
        for (k, b) in t.bytes().into_iter().enumerate() {
            bytes[k] += b;
        }
    }
    m.bytes_bite = bytes;
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Per creature, writes only itself. Health lost: over the footprint's texels, (hurt − its own bite's hurt where its own
/// bite touches the texel) × its cells there / its cells. Food gained: its own bite, min(food, want) × its share of want.
pub fn apply_creatures_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    nut: Res<NutritionMap>,
    map: Res<BiteMap>,
    mut m: ResMut<ActionsMetrics>,
    mut q: Query<(&Transform2, &mut Stats, &ActionChain), Without<Dead>>,
) {
    let t0 = Instant::now();
    let ws = *ws;
    let (st, nut, map): (&LodState, &NutritionMap, &BiteMap) = (&st, &nut, &map);
    if map.dirty.is_empty() {
        return; // no bite this tick
    }
    let kills = AtomicU32::new(0);
    let any_hurt = map.any_hurt;
    q.par_iter_mut().for_each(|(t, mut s, chain)| {
        if !any_hurt && chain.my_bite.is_none() {
            return; // no damage to take, no food to gain
        }
        let fp = footprint(t.pos, t.size, ws);
        let n = fp.w() * fp.h();
        if n <= 0 {
            return;
        }
        let cl = collision_of(t.layer.group());
        let ci = cl as usize;
        let mine = chain.my_bite.filter(|b| b.layer == cl);
        let mut dmg = 0.0f32;
        if any_hurt {
            for_hi_texels(st, fp, |_: IVec2| 1.0, |k, tex, cells, _| {
                let mut own = 0.0;
                if let Some(b) = mine {
                    if overlap_texels(b.rect(ws), k.texel_rect(tex)) > 0 {
                        own = b.hurt;
                    }
                }
                let h = *map.hurt[ci].texel_ref(k, tex);
                dmg += (h - own).max(0.0) * cells / n as f32;
            });
        }
        if dmg > 0.0 {
            let before = s.get(StatKind::Health);
            s.add(StatKind::Health, -dmg);
            if before > 0.0 && s.get(StatKind::Health) <= 0.0 {
                kills.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(b) = chain.my_bite {
            let bc = b.layer as usize;
            let per = b.power / b.area();
            let mut gain = 0.0f32;
            for_hi_texels(st, b.rect(ws), |_: IVec2| 1.0, |k, tex, cells, _| {
                let w = *map.want[bc].texel_ref(k, tex);
                if w > 0.0 {
                    let food = *nut.layers[bc].texel_ref(k, tex);
                    gain += taken(food, w) * (per * cells) / w;
                }
            });
            s.add(StatKind::Satiety, gain);
        }
    });
    m.kills += kills.into_inner();
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Food left with less than this after a bite is used up. A bite takes a share of what is left in its square and the rest
/// spreads over the footprint again, so without it the nutrition would shrink for a minute and never reach 0.
pub const CRUMBS: f32 = 0.25;

/// Per food near this tick's bites, writes only itself: loses what the biters took from its share (base per cell) of each
/// texel. Still food (plants) is found through the index, by the chunks that were bitten; loose food (corpses, poop) is
/// few, so all of it is asked.
#[allow(clippy::too_many_arguments)]
pub fn apply_food_system(
    st: Res<LodState>,
    ws: Res<WorldSize>,
    nut: Res<NutritionMap>,
    map: Res<BiteMap>,
    index: Res<StillIndex>,
    mut near: Local<Vec<Entity>>,
    mut m: ResMut<ActionsMetrics>,
    mut still: Query<(&Transform2, &mut Edible), With<MapStatic>>,
    mut loose: Query<(&Transform2, &mut Edible), Without<MapStatic>>,
) {
    let t0 = Instant::now();
    if map.dirty.is_empty() {
        return; // no bite this tick
    }
    let mut chunks: Vec<u32> = map.dirty.iter().flat_map(|&(_, k, t)| index.chunks_in(k.texel_rect(t))).collect();
    chunks.sort_unstable();
    chunks.dedup();
    near.clear();
    near.extend(chunks.iter().flat_map(|&c| index.touching(c)).filter(|e| e.food > 0.0).map(|e| e.entity));
    near.sort_unstable();
    near.dedup();
    for &e in near.iter() {
        if let Ok((t, mut food)) = still.get_mut(e) {
            eat(&st, &nut, &map, *ws, t, &mut food);
        }
    }
    loose.par_iter_mut().for_each(|(t, mut food)| eat(&st, &nut, &map, *ws, t, &mut food));
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Takes this tick's bites from one food. Writes it only when it lost something.
fn eat(st: &LodState, nut: &NutritionMap, map: &BiteMap, ws: WorldSize, t: &Transform2, food: &mut Mut<Edible>) {
    let nutrition = food.nutrition;
    let fp = footprint(t.pos, t.size, ws);
    let n = fp.w() * fp.h();
    if nutrition <= 0.0 || n <= 0 {
        return;
    }
    let ci = collision_of(t.layer.group()) as usize;
    let base = nutrition / n as f32;
    let mut loss = 0.0f32;
    for_hi_texels(st, fp, |_: IVec2| 1.0, |k, tex, cells, _| {
        let total = *nut.layers[ci].texel_ref(k, tex);
        if total <= 0.0 {
            return;
        }
        let want = *map.want[ci].texel_ref(k, tex);
        loss += taken(total, want) * (base * cells / total);
    });
    if loss > 0.0 {
        let left = nutrition - loss;
        food.nutrition = if left < CRUMBS { 0.0 } else { left };
    }
}

/// Food with nothing left is despawned.
pub fn despawn_eaten_system(mut commands: Commands, q: Query<(Entity, &Edible), Changed<Edible>>) {
    for (e, food) in &q {
        if food.nutrition <= 0.0 {
            commands.entity(e).despawn();
        }
    }
}

/// Sends this tick's SpawnRequests, in thread order.
pub fn emit_spawns_system(mut gathered: ResMut<Gathered>, mut writer: MessageWriter<SpawnRequest>) {
    for buf in gathered.spawns.iter_mut() {
        for s in buf.drain(..) {
            writer.write(s);
        }
    }
}
