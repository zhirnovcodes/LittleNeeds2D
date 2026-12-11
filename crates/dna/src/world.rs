//! The world DNA map: per collision layer, 3 slots per texel, each holding a sample index + 1 (0 = empty).
//! Samples are plain data in a free-list slab, not entities. spray_system stamps, expire_system frees.
//! Blind: it never looks at who stands in a cell.

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_platform::time::Instant;
use ln_core::{secs_to_ticks, to_texel, SimTick};
use actions::{SpawnKind, SpawnRequest};
use bevy_ecs::hierarchy::Children;
use maps::grid::{clamp_to_world, LayerGrid, TexRect, WorldSize};
use maps::{collision_of, CollisionLayer};

use crate::chain::{ChainKind, Dna};
use crate::genes::{Gene, MaleGene};
use crate::plugin::{DnaConfig, DnaMetrics};
use crate::repro::dna_of;
use crate::repro::Fetus;

/// Slots per texel per layer.
pub const SLOTS: usize = 3;

/// A sprayed DNA on a square of texels.
#[derive(Clone, Debug)]
pub struct Sample {
    pub dna: Dna,
    pub rect: TexRect,
    pub layer: CollisionLayer,
    /// SimTick at or after which expire_system frees it.
    pub expires: u64,
    /// Spray order: a larger stamp is newer.
    pub stamp: u64,
}

#[derive(Resource)]
pub struct DnaMap {
    pub layers: [LayerGrid<[u32; SLOTS]>; 2],
    samples: Vec<Option<Sample>>,
    free: Vec<u32>,
    next_stamp: u64,
    ws: WorldSize,
}

impl DnaMap {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            layers: [LayerGrid::new(ws, [0; SLOTS]), LayerGrid::new(ws, [0; SLOTS])],
            samples: Vec::new(),
            free: Vec::new(),
            next_stamp: 0,
            ws,
        }
    }

    /// Samples alive (stored, not yet freed).
    pub fn alive(&self) -> usize {
        self.samples.len() - self.free.len()
    }

    pub fn sample(&self, idx: u32) -> Option<&Sample> {
        self.samples.get(idx as usize)?.as_ref()
    }

    /// Stores the sample and writes its index into every cell of rect (clipped to the world). Each cell takes a
    /// free slot, or replaces its oldest one when all are full. None when the rect is off the map.
    pub fn stamp(&mut self, dna: Dna, rect: TexRect, layer: CollisionLayer, expires: u64) -> Option<u32> {
        let rect = rect.clip(self.ws);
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
        let code = idx + 1;
        let c = layer as usize;
        for (x, y) in rect.cells() {
            let i = self.layers[c].idx(x as u32, y as u32);
            let mut slots = *self.layers[c].at_mut(i);
            if let Some(s) = slots.iter_mut().find(|s| **s == 0) {
                *s = code;
            } else {
                let oldest = (0..SLOTS)
                    .min_by_key(|&k| self.samples[(slots[k] - 1) as usize].as_ref().map(|s| s.stamp).unwrap_or(0))
                    .unwrap_or(0);
                slots[oldest] = code;
            }
            *self.layers[c].at_mut(i) = slots;
        }
        Some(idx)
    }

    /// Takes the sample out: its slots are cleared in every cell it covers, and its index is reused.
    pub fn remove(&mut self, idx: u32) -> Option<Sample> {
        let s = self.samples.get_mut(idx as usize)?.take()?;
        let code = idx + 1;
        let c = s.layer as usize;
        for (x, y) in s.rect.cells() {
            let i = self.layers[c].idx(x as u32, y as u32);
            for v in self.layers[c].at_mut(i).iter_mut() {
                if *v == code {
                    *v = 0;
                }
            }
        }
        self.free.push(idx);
        Some(s)
    }

    /// The newest sample in the slots under rect on layer; None when the cells are empty.
    pub fn newest_under(&self, layer: CollisionLayer, rect: TexRect) -> Option<u32> {
        let c = layer as usize;
        let mut best: Option<(u64, u32)> = None;
        for (x, y) in rect.clip(self.ws).cells() {
            for v in self.layers[c].get(x as u32, y as u32) {
                if v == 0 {
                    continue;
                }
                let idx = v - 1;
                if let Some(s) = self.sample(idx) {
                    if best.map_or(true, |(st, _)| s.stamp > st) {
                        best = Some((s.stamp, idx));
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// Frees every sample whose expiry tick has come. Returns how many.
    pub fn expire(&mut self, tick: u64) -> u32 {
        let due: Vec<u32> = self
            .samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().filter(|s| s.expires <= tick).map(|_| i as u32))
            .collect();
        for &i in &due {
            self.remove(i);
        }
        due.len() as u32
    }
}

/// Stamps one sample per SpawnRequest of kind Dna: the parent's Dna, on a spray_size square at the request's
/// position. Single thread (sprays are rare).
pub fn spray_system(
    mut map: ResMut<DnaMap>,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    mut requests: MessageReader<SpawnRequest>,
    children: Query<&Children>,
    dnas: Query<&Dna, Without<Fetus>>,
    mut metrics: ResMut<DnaMetrics>,
) {
    let t0 = Instant::now();
    metrics.ms = 0.0;
    for req in requests.read() {
        if req.kind != SpawnKind::Dna {
            continue;
        }
        let Some(dna) = dna_of(req.parent, &children, &dnas) else { continue };
        let male = MaleGene::from_mat(&dna.mat(ChainKind::Male, 0));
        let centre = clamp_to_world(to_texel(req.pos), *ws);
        let n = male.spray_size.max(1) as i32;
        let s = (n - 1) / 2;
        let rect = TexRect { x0: centre.x - s, y0: centre.y - s, x1: centre.x - s + n, y1: centre.y - s + n };
        let expires = tick.0 + secs_to_ticks(male.sample_life) as u64;
        if map.stamp(dna, rect, collision_of(req.layer.group()), expires).is_some() {
            metrics.sprays += 1;
        }
    }
    metrics.samples_alive = map.alive();
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Frees expired samples, every expire_every_ticks.
pub fn expire_system(tick: Res<SimTick>, cfg: Res<DnaConfig>, mut map: ResMut<DnaMap>, mut metrics: ResMut<DnaMetrics>) {
    if tick.0 % cfg.expire_every_ticks.max(1) as u64 != 0 {
        return;
    }
    let t0 = Instant::now();
    map.expire(tick.0);
    metrics.samples_alive = map.alive();
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}
