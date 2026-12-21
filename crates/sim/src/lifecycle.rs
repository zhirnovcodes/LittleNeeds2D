//! Life and death of the sim's own objects and of creatures' bookkeeping: corpses, poop, decay, lifespans and
//! generations, births and pregnancies. All of it runs in SimSet::Lifecycle (after stats). Grass has its own module.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::{Added, Commands, Query, Res, ResMut};
use bevy_ecs::resource::Resource;
use ln_core::{Layer, Render, Rgba8, SimTick, Transform2, TICK_HZ};
use actions::{SpawnKind, SpawnRequest};
use dna::build::{build_poop, Species};
use dna::chain::{ChainKind, Dna, Gene};
use dna::genes::PoopGene;
use dna::repro::{dna_of, Born, Pregnant};
use dna::species::SpeciesRegistry;
use maps::Edible;
use stats::{DeathCause, Died, DnaRef};

use crate::metrics::Recorder;
use crate::tuning::Objects;

/// A creature's lifespan bookkeeping: when it entered the pond, and whether it was a founder (started at a random age).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifespan {
    pub start_tick: u64,
    pub founder: bool,
}

/// Generation: founders are 0, a child is its mother's + 1.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generation(pub u32);

#[derive(Component, Clone, Copy, Debug)]
pub struct Corpse;

/// On a corpse: the species of the creature it was, so the game draws it with that creature's picture. Not a Species
/// component, so queries for living creatures never see it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remains(pub dna::SpeciesId);

#[derive(Component, Clone, Copy, Debug)]
pub struct Poop;

#[derive(Component, Clone, Copy, Debug)]
pub struct Rock;

/// Corpses and poop: nutrition falls linearly to 0 over life_ticks from start_tick.
#[derive(Component, Clone, Copy, Debug)]
pub struct Decay {
    pub start_tick: u64,
    pub life_ticks: u64,
    pub initial: f32,
}

/// What the sim reads from the scenario while it runs.
#[derive(Resource, Clone, Debug)]
pub struct SimSettings {
    pub objects: Objects,
    pub speed: f64,
}

/// The darker colour a corpse is drawn in.
pub fn darkened(c: Rgba8) -> Rgba8 {
    Rgba8::new(c.r / 2, c.g / 2, c.b / 2, c.a)
}

/// Every Corpse and Poop: nutrition falls to its linear target (bites already taken stay taken); at the end of its
/// life the rest is lost and the item is despawned.
pub fn decay_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rec: ResMut<Recorder>,
    mut q: Query<(Entity, &mut Edible, &Decay)>,
) {
    let now = tick.0;
    for (e, mut food, d) in &mut q {
        let age = now.saturating_sub(d.start_tick);
        if age >= d.life_ticks {
            rec.food.decayed += food.nutrition.max(0.0) as f64;
            commands.entity(e).despawn();
            continue;
        }
        let target = d.initial * (1.0 - age as f32 / d.life_ticks as f32);
        if food.nutrition > target {
            rec.food.decayed += (food.nutrition - target) as f64;
            food.nutrition = target.max(0.0);
        }
    }
}

/// Died: records the lifespan and the cause, leaves a Corpse at the creature's place, then despawns the creature
/// with its Dna entity and any fetus (both are linked to it).
pub fn corpse_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    objects: Res<SimSettings>,
    registry: Res<SpeciesRegistry>,
    mut died: MessageReader<Died>,
    mut rec: ResMut<Recorder>,
    creatures: Query<(&Transform2, &Render, &Species, Option<&Lifespan>)>,
) {
    let now = tick.0;
    for d in died.read() {
        let Ok((t, render, species, life)) = creatures.get(d.entity) else { continue };
        let name = registry.get(species.0).map(|i| i.name.clone()).unwrap_or_else(|| "?".into());
        let cause = match d.cause {
            DeathCause::Health => "health",
            DeathCause::Starved => "starved",
        };
        let lifespan_s = life.map(|l| now.saturating_sub(l.start_tick) as f64 / TICK_HZ).unwrap_or(0.0);
        let founder = life.map(|l| l.founder).unwrap_or(true);
        rec.record_death(&name, cause, lifespan_s, founder, now);

        let nutrition = t.size * t.size * objects.objects.corpse.nutrition_per_texel;
        let life_ticks = (objects.objects.corpse.life_s * TICK_HZ as f32).round().max(1.0) as u64;
        commands.spawn((
            // Facing the way the creature died, so it is drawn like the creature it was (Remains).
            Transform2 { pos: t.pos, size: t.size, layer: Layer::Ground, rot: t.rot },
            Render::new(darkened(render.color())).with_order(ln_core::draw_order::CORPSE),
            Edible { nutrition },
            Corpse,
            Remains(species.0),
            Decay { start_tick: now, life_ticks, initial: nutrition },
        ));
        rec.food.spawned += nutrition as f64;
        commands.entity(d.entity).despawn();
    }
}

/// A child is born: its Lifespan starts now and its Generation is its mother's + 1. Records the birth and, for a
/// new species, the message the mixing sent.
pub fn birth_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    registry: Res<SpeciesRegistry>,
    mut born: MessageReader<Born>,
    mut rec: ResMut<Recorder>,
    generations: Query<&Generation>,
    species: Query<&Species>,
) {
    let now = tick.0;
    for b in born.read() {
        let generation = generations.get(b.mother).map(|g| g.0 + 1).unwrap_or(1);
        commands.entity(b.child).insert((Lifespan { start_tick: now, founder: false }, Generation(generation)));
        let name = species
            .get(b.child)
            .ok()
            .and_then(|s| registry.get(s.0))
            .map(|i| i.name.clone())
            .unwrap_or_else(|| "?".into());
        rec.record_birth(&name, generation, now);
    }
}

/// Births and new species are in the mixing messages; this sees the pregnancies as they start.
pub fn pregnancy_system(new: Query<Entity, Added<Pregnant>>, mut rec: ResMut<Recorder>) {
    for e in &new {
        rec.mothers.insert(e);
        rec.pregnancies += 1;
    }
}

/// Poop requests become Poop. A request whose parent is gone is dropped and counted.
pub fn poop_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    settings: Res<SimSettings>,
    mut requests: MessageReader<SpawnRequest>,
    refs: Query<&DnaRef>,
    dnas: Query<&Dna>,
    mut rec: ResMut<Recorder>,
) {
    let now = tick.0;
    for req in requests.read() {
        if req.kind != SpawnKind::Poop {
            continue;
        }
        let Some(dna) = dna_of(req.parent, &refs, &dnas) else {
            rec.poop_dropped += 1;
            continue;
        };
        let gene = PoopGene::from_mat(&dna.mat(ChainKind::Poop, 0));
        let life_ticks = (settings.objects.poop.life_s * TICK_HZ as f32).round().max(1.0) as u64;
        rec.food.spawned += gene.nutrition as f64;
        commands.spawn((
            build_poop(&dna, req.pos),
            Poop,
            Decay { start_tick: now, life_ticks, initial: gene.nutrition },
        ));
    }
}
