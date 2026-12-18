//! Bites and food. A bite is stamped into the bite map (one writer); every creature and every food
//! then applies what landed on its own footprint to itself. No entity lookups, no writes to others.

use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, MessageWriter};
use bevy_ecs::prelude::{Commands, Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_platform::time::Instant;
use bevy_utils::Parallel;
use ln_core::{IVec2, Layer, Transform2, Vec2};
use maps::{collision_of, footprint, CollisionLayer, Edible, LayerGrid, NutritionMap, TexRect, WorldSize};
use stats::{Dead, StatKind, Stats};

use crate::chain::ActionChain;
use crate::plugin::ActionsMetrics;

/// One bite: a square of `size` texels per side centred on `cell`, on one collision layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bite {
    pub cell: IVec2,
    pub layer: CollisionLayer,
    /// Health per fully covered body; the most nutrition the square asks for.
    pub power: f32,
    /// Texels per side (odd).
    pub size: u8,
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

    /// Texels in the nominal square; the bite's want is power spread over this.
    pub fn area(&self) -> f32 {
        let n = self.size.max(1) as f32;
        n * n
    }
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

/// Per collision layer: hurt is the sum of bite powers covering a texel; want is the food asked for
/// on the texel (power / bite texels, summed). dirty lists the squares stamped this tick.
#[derive(Resource)]
pub struct BiteMap {
    pub hurt: [LayerGrid<f32>; 2],
    pub want: [LayerGrid<f32>; 2],
    pub dirty: Vec<(CollisionLayer, TexRect)>,
}

impl BiteMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            hurt: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
            want: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
            dirty: Vec::new(),
        }
    }
}

/// Bites and spawn requests gathered per thread by the run loop, drained by the stamp and send systems.
#[derive(Resource, Default)]
pub struct Gathered {
    pub bites: Parallel<Vec<Bite>>,
    pub spawns: Parallel<Vec<SpawnRequest>>,
}

/// Health lost by a body: the bite power under its footprint (the hurt sum over the footprint),
/// minus the actor's own bite (own_overlap, already multiplied by power), spread over its texels.
pub fn damage(hurt_sum_over_fp: f32, own_overlap: f32, fp_texels: u32) -> f32 {
    if fp_texels == 0 {
        return 0.0;
    }
    ((hurt_sum_over_fp - own_overlap) / fp_texels as f32).max(0.0)
}

/// Food one texel gives to a bite: min(food there, food asked).
pub fn taken(nutrition: f32, want: f32) -> f32 {
    nutrition.min(want).max(0.0)
}

/// Texels two rectangles share.
pub fn overlap_texels(a: TexRect, b: TexRect) -> u32 {
    let w = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0);
    let h = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0);
    (w * h) as u32
}

/// Single thread: clear last tick's squares, then stamp this tick's bites.
pub fn stamp_system(
    ws: Res<WorldSize>,
    mut map: ResMut<BiteMap>,
    mut gathered: ResMut<Gathered>,
    mut m: ResMut<ActionsMetrics>,
) {
    let t0 = Instant::now();
    let ws = *ws;
    let map: &mut BiteMap = &mut map;
    for (cl, r) in map.dirty.drain(..) {
        let c = cl as usize;
        for (x, y) in r.cells() {
            let i = map.hurt[c].idx(x as u32, y as u32);
            *map.hurt[c].at_mut(i) = 0.0;
            *map.want[c].at_mut(i) = 0.0;
        }
    }
    let mut count = 0u32;
    for buf in gathered.bites.iter_mut() {
        for b in buf.drain(..) {
            let r = b.rect(ws);
            let c = b.layer as usize;
            let per = b.power / b.area();
            for (x, y) in r.cells() {
                let i = map.hurt[c].idx(x as u32, y as u32);
                *map.hurt[c].at_mut(i) += b.power;
                *map.want[c].at_mut(i) += per;
            }
            map.dirty.push((b.layer, r));
            count += 1;
        }
    }
    m.bites += count;
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Per creature, writes only itself: hurt from the bite map (minus its own bite), and the gain of its own bite.
pub fn apply_creatures_system(
    ws: Res<WorldSize>,
    nut: Res<NutritionMap>,
    map: Res<BiteMap>,
    mut m: ResMut<ActionsMetrics>,
    mut q: Query<(&Transform2, &mut Stats, &ActionChain), Without<Dead>>,
) {
    let t0 = Instant::now();
    let ws = *ws;
    let (nut, map): (&NutritionMap, &BiteMap) = (&nut, &map);
    let kills = AtomicU32::new(0);
    q.par_iter_mut().for_each(|(t, mut s, chain)| {
        let fp = footprint(t.pos, t.size, ws);
        let n = fp.w() * fp.h();
        if n <= 0 {
            return;
        }
        let cl = collision_of(t.layer.group());
        let ci = cl as usize;
        let mut hurt_sum = 0.0f32;
        for (x, y) in fp.cells() {
            hurt_sum += map.hurt[ci].get(x as u32, y as u32);
        }
        let own = match chain.my_bite {
            Some(b) if b.layer == cl => b.power * overlap_texels(b.rect(ws), fp) as f32,
            _ => 0.0,
        };
        let dmg = damage(hurt_sum, own, n as u32);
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
            for (x, y) in b.rect(ws).cells() {
                let w = map.want[bc].get(x as u32, y as u32);
                if w > 0.0 {
                    gain += taken(nut.level3(b.layer, ln_core::IVec2::new(x as i32, y as i32)), w) * per / w;
                }
            }
            s.add(StatKind::Satiety, gain);
        }
    });
    m.kills += kills.into_inner();
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Per food, writes only itself: loses what the biters took from its share of each texel.
pub fn apply_food_system(
    ws: Res<WorldSize>,
    nut: Res<NutritionMap>,
    map: Res<BiteMap>,
    mut m: ResMut<ActionsMetrics>,
    mut q: Query<(&Transform2, &mut Edible)>,
) {
    let t0 = Instant::now();
    let ws = *ws;
    let (nut, map): (&NutritionMap, &BiteMap) = (&nut, &map);
    q.par_iter_mut().for_each(|(t, mut e)| {
        if e.nutrition <= 0.0 {
            return;
        }
        let fp = footprint(t.pos, t.size, ws);
        let n = fp.w() * fp.h();
        if n <= 0 {
            return;
        }
        let cl = collision_of(t.layer.group());
        let ci = cl as usize;
        let base = e.nutrition / n as f32;
        let mut loss = 0.0f32;
        for (x, y) in fp.cells() {
            let total = nut.level3(cl, ln_core::IVec2::new(x as i32, y as i32));
            if total <= 0.0 {
                continue;
            }
            let want = map.want[ci].get(x as u32, y as u32);
            loss += taken(total, want) * (base / total);
        }
        if loss > 0.0 {
            e.nutrition = (e.nutrition - loss).max(0.0);
        }
    });
    m.ms_bite += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Food with nothing left is despawned.
pub fn despawn_eaten_system(mut commands: Commands, q: Query<(Entity, &Edible)>) {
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
